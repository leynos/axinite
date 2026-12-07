//! Same-session dispatch observation for late frames.

use super::*;

/// A tool that returns immediately and records that it ran.
struct InstantTool {
    calls: Arc<AtomicUsize>,
}

impl NativeTool for InstantTool {
    fn name(&self) -> &str {
        "instant"
    }

    fn description(&self) -> &str {
        "returns immediately"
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

async fn instant_broker(calls: &Arc<AtomicUsize>) -> Arc<BrokerContext> {
    let registry = ToolRegistry::new();
    registry.register_sync(Arc::new(InstantTool {
        calls: Arc::clone(calls),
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
    Arc::new(
        BrokerContext::new(services, &["instant".to_string()])
            .await
            .expect("broker"),
    )
}

fn instant_call(call_id: u64) -> HelperToParent {
    HelperToParent::HostCall(HostCall {
        run_id: "session".to_string(),
        call_id,
        name: "instant".to_string(),
        arguments: serde_json::json!({}),
    })
}

/// A terminal after a completed callback is recognised as post-dispatch.
#[tokio::test]
async fn a_terminal_after_a_completed_callback_keeps_the_warning() {
    let calls = Arc::new(AtomicUsize::new(0));
    let broker = instant_broker(&calls).await;
    let request = request();
    let job_ctx = JobContext::default();
    let (mut frame_writer, mut frame_reader) = duplex(1 << 20);
    let (mut control_writer, control_reader) = duplex(1 << 20);
    tokio::spawn(async move {
        write(&mut frame_writer, &instant_call(1)).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        write(
            &mut frame_writer,
            &HelperToParent::Terminal(Terminal {
                run_id: "session".to_string(),
                outcome: TerminalOutcome::Completed {
                    result: serde_json::json!({}),
                    state: serde_json::json!({}),
                },
            }),
        )
        .await;
    });
    let dispatched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut session = Session {
        stdin: &mut control_writer,
        stdout: &mut frame_reader,
        request: &request,
        broker: &broker,
        job_ctx: &job_ctx,
        dispatched: &dispatched,
        deadline: tokio::time::Instant::now() + Duration::from_millis(20),
    };

    let result = session.drive().await;
    drop(control_reader);
    assert!(
        matches!(&result, Err(RunError::PostDispatchFailure(message))
            if message.contains("timed out after a tool callback")),
        "{result:?}"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1, "the first callback ran");
    assert!(dispatched.load(Ordering::SeqCst));
}

/// A second callback after a completed one is recognised as post-dispatch.
#[tokio::test]
async fn a_second_callback_after_a_completed_one_keeps_the_warning() {
    let calls = Arc::new(AtomicUsize::new(0));
    let broker = instant_broker(&calls).await;
    let request = request();
    let job_ctx = JobContext::default();
    let (mut frame_writer, mut frame_reader) = duplex(1 << 20);
    let (mut control_writer, control_reader) = duplex(1 << 20);
    tokio::spawn(async move {
        write(&mut frame_writer, &instant_call(1)).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        write(&mut frame_writer, &instant_call(2)).await;
    });
    let dispatched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut session = Session {
        stdin: &mut control_writer,
        stdout: &mut frame_reader,
        request: &request,
        broker: &broker,
        job_ctx: &job_ctx,
        dispatched: &dispatched,
        deadline: tokio::time::Instant::now() + Duration::from_millis(20),
    };

    let result = session.drive().await;
    drop(control_reader);
    assert!(
        matches!(&result, Err(RunError::PostDispatchFailure(message))
            if message.contains("timed out after a tool callback")),
        "{result:?}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "only the first callback may run"
    );
    assert!(dispatched.load(Ordering::SeqCst));
}
