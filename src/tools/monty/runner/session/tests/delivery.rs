//! Refusal-delivery behaviour.

use super::*;

/// A closed control pipe preserves a transport failure for a pre-dispatch
/// denial.
#[tokio::test]
async fn a_closed_control_pipe_preserves_the_transport_error() {
    struct Guarded;

    impl NativeTool for Guarded {
        fn name(&self) -> &str {
            "guarded"
        }

        fn description(&self) -> &str {
            "requires approval"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object", "properties": {}})
        }

        async fn execute(
            &self,
            _params: serde_json::Value,
            _ctx: &JobContext,
        ) -> Result<ToolOutput, ToolError> {
            Ok(ToolOutput::success(serde_json::Value::Null, Duration::ZERO))
        }

        fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
            ApprovalRequirement::Always
        }
    }

    let registry = ToolRegistry::new();
    registry.register_sync(Arc::new(Guarded));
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
        BrokerContext::new(services, &["guarded".to_string()])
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
            name: "guarded".to_string(),
            arguments: serde_json::json!({}),
        }),
    )
    .await;
    drop(frame_writer);
    let (mut control_writer, control_reader) = duplex(1 << 20);
    drop(control_reader);
    let dispatched = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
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
        matches!(&result, Err(RunError::RuntimeCrash(message))
            if message.contains("cannot write")),
        "{result:?}"
    );
}

/// A successful callback whose result cannot be delivered stays a
/// post-dispatch failure.
///
/// The tool's effect already happened even though the guest never received
/// the value, so reporting only the transport error would wrongly suggest
/// that retrying the run is safe.
#[tokio::test]
async fn a_closed_control_pipe_keeps_a_successful_callback_post_dispatch() {
    struct Effectful {
        calls: Arc<AtomicUsize>,
    }

    impl NativeTool for Effectful {
        fn name(&self) -> &str {
            "effectful"
        }

        fn description(&self) -> &str {
            "runs once and returns a value"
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
    registry.register_sync(Arc::new(Effectful {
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
        BrokerContext::new(services, &["effectful".to_string()])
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
            name: "effectful".to_string(),
            arguments: serde_json::json!({}),
        }),
    )
    .await;
    drop(frame_writer);
    let (mut control_writer, control_reader) = duplex(1 << 20);
    drop(control_reader);
    let dispatched = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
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
            if message.contains("could not be delivered")),
        "{result:?}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "the callback must have run before the delivery failed"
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
