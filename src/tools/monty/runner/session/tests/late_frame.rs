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

/// Read one length-framed message from the control pipe.
async fn read_one_frame<R: tokio::io::AsyncRead + Unpin>(reader: &mut R) -> Vec<u8> {
    let mut length = [0_u8; 4];
    reader.read_exact(&mut length).await.expect("frame length");
    let mut payload = vec![0_u8; u32::from_be_bytes(length) as usize];
    reader.read_exact(&mut payload).await.expect("frame body");
    payload
}

/// A terminal after a completed callback is recognized as post-dispatch.
///
/// Time is paused and the late frame is delivered only after the first
/// resume is observed and the clock is advanced past the deadline, so the
/// post-mediation timeout cannot satisfy the test first.
#[tokio::test(start_paused = true)]
async fn a_terminal_after_a_completed_callback_keeps_the_warning() {
    let calls = Arc::new(AtomicUsize::new(0));
    let broker = instant_broker(&calls).await;
    let request = request();
    let job_ctx = JobContext::default();
    let (mut frame_writer, mut frame_reader) = duplex(1 << 20);
    let (mut control_writer, mut control_reader) = duplex(1 << 20);
    let (late_go, late_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        write(&mut frame_writer, &instant_call(1)).await;
        let _ = late_rx.await;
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
    let orchestrator = tokio::spawn(async move {
        let _resume = read_one_frame(&mut control_reader).await;
        tokio::time::advance(Duration::from_millis(200)).await;
        let _ = late_go.send(());
    });
    let dispatched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut session = Session {
        stdin: &mut control_writer,
        stdout: &mut frame_reader,
        request: &request,
        broker: &broker,
        job_ctx: &job_ctx,
        dispatched: &dispatched,
        deadline: tokio::time::Instant::now() + Duration::from_millis(100),
    };

    let result = session.drive().await;
    orchestrator.await.expect("orchestrator");
    assert!(
        matches!(&result, Err(RunError::PostDispatchFailure(message))
            if message.contains("timed out after a tool callback")),
        "{result:?}"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1, "the first callback ran");
    assert!(dispatched.load(Ordering::SeqCst));
}

/// A second callback after a completed one is recognized as post-dispatch.
#[tokio::test(start_paused = true)]
async fn a_second_callback_after_a_completed_one_keeps_the_warning() {
    let calls = Arc::new(AtomicUsize::new(0));
    let broker = instant_broker(&calls).await;
    let request = request();
    let job_ctx = JobContext::default();
    let (mut frame_writer, mut frame_reader) = duplex(1 << 20);
    let (mut control_writer, mut control_reader) = duplex(1 << 20);
    let (late_go, late_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        write(&mut frame_writer, &instant_call(1)).await;
        let _ = late_rx.await;
        write(&mut frame_writer, &instant_call(2)).await;
    });
    let orchestrator = tokio::spawn(async move {
        let _resume = read_one_frame(&mut control_reader).await;
        tokio::time::advance(Duration::from_millis(200)).await;
        let _ = late_go.send(());
    });
    let dispatched = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut session = Session {
        stdin: &mut control_writer,
        stdout: &mut frame_reader,
        request: &request,
        broker: &broker,
        job_ctx: &job_ctx,
        dispatched: &dispatched,
        deadline: tokio::time::Instant::now() + Duration::from_millis(100),
    };

    let result = session.drive().await;
    orchestrator.await.expect("orchestrator");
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
