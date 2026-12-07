//! Deadline warnings after a callback may already have run.

use super::*;

/// A terminal at the deadline after a callback keeps the warning.
#[tokio::test]
async fn a_terminal_at_the_deadline_after_a_callback_keeps_the_warning() {
    let calls = Arc::new(AtomicUsize::new(0));
    let broker = broker(&calls).await;
    let request = request();
    let job_ctx = JobContext::default();
    let frames = [HelperToParent::Terminal(Terminal {
        run_id: "session".to_string(),
        outcome: TerminalOutcome::Completed {
            result: serde_json::json!({}),
            state: serde_json::json!({}),
        },
    })];

    let (result, _) = drive_with_dispatched(
        SessionInputs {
            frames: &frames,
            deadline: tokio::time::Instant::now() - Duration::from_millis(1),
            broker: &broker,
            request: &request,
            job_ctx: &job_ctx,
        },
        true,
    )
    .await;

    assert!(
        matches!(&result, Err(RunError::PostDispatchFailure(message))
            if message.contains("timed out after a tool callback")),
        "{result:?}"
    );
}

/// A callback at the deadline after a prior callback keeps the warning.
#[tokio::test]
async fn a_callback_at_the_deadline_after_a_prior_callback_keeps_the_warning() {
    let calls = Arc::new(AtomicUsize::new(0));
    let broker = broker(&calls).await;
    let request = request();
    let job_ctx = JobContext::default();
    let frames = [host_call(1)];

    let (result, _) = drive_with_dispatched(
        SessionInputs {
            frames: &frames,
            deadline: tokio::time::Instant::now() - Duration::from_millis(1),
            broker: &broker,
            request: &request,
            job_ctx: &job_ctx,
        },
        true,
    )
    .await;

    assert!(
        matches!(&result, Err(RunError::PostDispatchFailure(message))
            if message.contains("timed out after a tool callback")),
        "{result:?}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "the late callback must not run"
    );
}

/// A callback that completes after the deadline keeps its post-dispatch
/// warning and is not reported as a plain timeout.
///
/// Time is paused: the tool advances the clock past the deadline while it
/// runs, so the callback definitely had its effect before the session
/// notices the deadline.
#[tokio::test(start_paused = true)]
async fn a_callback_past_the_deadline_keeps_the_post_dispatch_warning() {
    struct SlowEffectful {
        calls: Arc<AtomicUsize>,
    }

    impl NativeTool for SlowEffectful {
        fn name(&self) -> &str {
            "slow_effectful"
        }

        fn description(&self) -> &str {
            "runs, advances the clock past the deadline, and returns a value"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object", "properties": {}})
        }

        async fn execute(
            &self,
            _params: serde_json::Value,
            _ctx: &JobContext,
        ) -> Result<ToolOutput, ToolError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::advance(Duration::from_secs(2)).await;
            Ok(ToolOutput::success(
                serde_json::json!({"ok": true}),
                Duration::ZERO,
            ))
        }

        fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
            ApprovalRequirement::Never
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let registry = ToolRegistry::new();
    registry.register_sync(Arc::new(SlowEffectful {
        calls: Arc::clone(&calls),
    }));
    let services = BrokerServices {
        tools: Arc::new(registry),
        safety: Arc::new(SafetyLayer::new(&SafetyConfig {
            max_output_length: 100_000,
            injection_check_enabled: false,
        })),
        hooks: None,
        policy: CallerPolicy {
            user_id: "test".to_string(),
            hook_context: "test".to_string(),
            auto_approved: Default::default(),
            permitted: Default::default(),
        },
    };
    let broker = Arc::new(
        BrokerContext::new(services, &["slow_effectful".to_string()])
            .await
            .expect("broker"),
    );
    let request = request();
    let (mut frame_writer, mut frame_reader) = duplex(1 << 20);
    write(
        &mut frame_writer,
        &HelperToParent::HostCall(HostCall {
            run_id: "session".to_string(),
            call_id: 1,
            name: "slow_effectful".to_string(),
            arguments: serde_json::json!({}),
        }),
    )
    .await;
    drop(frame_writer);
    let (mut control_writer, control_reader) = duplex(1 << 20);
    drop(control_reader);
    let dispatched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut session = Session {
        stdin: &mut control_writer,
        stdout: &mut frame_reader,
        request: &request,
        broker: &broker,
        job_ctx: &JobContext::default(),
        dispatched: &dispatched,
        deadline: tokio::time::Instant::now() + Duration::from_secs(1),
    };

    let result = session.drive().await;
    assert!(
        matches!(&result, Err(RunError::PostDispatchFailure(message))
            if message.contains("timed out after a tool callback")),
        "{result:?}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "the callback must have run before the deadline was noticed"
    );
    assert!(
        dispatched.load(Ordering::SeqCst),
        "the shared dispatch flag must record the effect"
    );
}

/// An effectful callback that returns an error keeps the warning.
///
/// A tool error does not prove that the callback had no effect, so the
/// broker's denial is post-dispatch and the caller must be warned.
#[tokio::test]
async fn an_effectful_callback_that_fails_keeps_the_warning() {
    struct FailingEffectful {
        calls: Arc<AtomicUsize>,
    }

    impl NativeTool for FailingEffectful {
        fn name(&self) -> &str {
            "failing_effectful"
        }

        fn description(&self) -> &str {
            "runs and then reports a failure"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object", "properties": {}})
        }

        async fn execute(
            &self,
            _params: serde_json::Value,
            _ctx: &JobContext,
        ) -> Result<ToolOutput, ToolError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(ToolError::ExecutionFailed(
                "intentional failure".to_string(),
            ))
        }

        fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
            ApprovalRequirement::Never
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let registry = ToolRegistry::new();
    registry.register_sync(Arc::new(FailingEffectful {
        calls: Arc::clone(&calls),
    }));
    let services = BrokerServices {
        tools: Arc::new(registry),
        safety: Arc::new(SafetyLayer::new(&SafetyConfig {
            max_output_length: 100_000,
            injection_check_enabled: false,
        })),
        hooks: None,
        policy: CallerPolicy {
            user_id: "test".to_string(),
            hook_context: "test".to_string(),
            auto_approved: Default::default(),
            permitted: Default::default(),
        },
    };
    let broker = Arc::new(
        BrokerContext::new(services, &["failing_effectful".to_string()])
            .await
            .expect("broker"),
    );
    let request = request();
    let (mut frame_writer, mut frame_reader) = duplex(1 << 20);
    write(
        &mut frame_writer,
        &HelperToParent::HostCall(HostCall {
            run_id: "session".to_string(),
            call_id: 1,
            name: "failing_effectful".to_string(),
            arguments: serde_json::json!({}),
        }),
    )
    .await;
    drop(frame_writer);
    let (mut control_writer, control_reader) = duplex(1 << 20);
    drop(control_reader);
    let dispatched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut session = Session {
        stdin: &mut control_writer,
        stdout: &mut frame_reader,
        request: &request,
        broker: &broker,
        job_ctx: &JobContext::default(),
        dispatched: &dispatched,
        deadline: tokio::time::Instant::now() + Duration::from_secs(30),
    };

    let result = session.drive().await;
    assert!(
        matches!(&result, Err(RunError::PostDispatchFailure(message))
            if message.contains("intentional failure")),
        "{result:?}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "the failing callback must have run"
    );
}
