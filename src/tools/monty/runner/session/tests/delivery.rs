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
    let mut session = Session {
        stdin: &mut control_writer,
        stdout: &mut frame_reader,
        request: &request,
        broker: &broker,
        job_ctx: &JobContext::default(),
        deadline: tokio::time::Instant::now() + Duration::from_secs(30),
    };

    let result = session.drive().await;
    assert!(
        matches!(&result, Err(RunError::RuntimeCrash(message))
            if message.contains("cannot write")),
        "{result:?}"
    );
}
