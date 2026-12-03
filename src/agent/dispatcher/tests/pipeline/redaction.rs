//! Redaction properties of the dispatcher pipeline.
//!
//! A failed tool's error text is a display sink once it reaches a status
//! update; the same sanitization the inline path uses must run here too.

use super::*;

/// A credential-shaped string the leak detector refuses to pass through.
const LEAKED_SECRET: &str = concat!(
    "sk-ant-api03-",
    "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
);

/// A tool that fails with a secret in its error text.
///
/// The error is what the batch receives; the status sink must not repeat it.
struct LeakyFailureTool;

impl NativeTool for LeakyFailureTool {
    fn name(&self) -> &str {
        "leaky_tool"
    }

    fn description(&self) -> &str {
        "Fails with a credential in the error text"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type": "object", "properties": {}})
    }

    async fn execute(
        &self,
        _params: serde_json::Value,
        _ctx: &JobContext,
    ) -> Result<ToolOutput, ToolError> {
        Err(ToolError::ExecutionFailed(format!(
            "the upstream endpoint rejected {LEAKED_SECRET}"
        )))
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }

    fn requires_sanitization(&self) -> bool {
        true
    }
}

#[tokio::test]
async fn parallel_batch_statuses_do_not_echo_a_failed_tools_secret() {
    let provider: Arc<dyn crate::llm::LlmProvider> = Arc::new(PipelineProvider {
        name: "pipeline-leak",
        tool_calls: vec![
            crate::llm::ToolCall {
                id: "call_echo".to_string(),
                name: "echo".to_string(),
                arguments: serde_json::json!({"message": "hello"}),
            },
            crate::llm::ToolCall {
                id: "call_leaky".to_string(),
                name: "leaky_tool".to_string(),
                arguments: serde_json::json!({}),
            },
        ],
        final_text: "handled the failure",
        observed_tool_message_counts: Arc::new(StdMutex::new(Vec::new())),
    });
    let tools: Vec<Arc<dyn crate::tools::Tool>> = vec![Arc::new(LeakyFailureTool)];
    let (agent, statuses) = make_pipeline_agent(provider, tools, 6, false)
        .await
        .expect_valid("make_pipeline_agent should build");
    let (_session, _thread_id, message, ctx) = build_run_loop_ctx("run both tools").await;

    let _ = agent
        .run_agentic_loop(&message, ctx)
        .await
        .expect_valid("a failed tool should not fail the turn");

    let captured = statuses.lock().expect_valid("statuses lock poisoned");
    assert!(
        captured.iter().any(|status| matches!(
            status,
            StatusUpdate::ToolCompleted { name, success, .. }
                if name == "leaky_tool" && !*success
        )),
        "expected a failed ToolCompleted for `leaky_tool`, got: {captured:?}"
    );
    assert!(
        !format!("{captured:?}").contains(LEAKED_SECRET),
        "the error text must be sanitized before any status sink: {captured:?}"
    );
}

/// A sentinel that must never surface outside the call itself.
const SENTINEL: &str = "SENTINEL-TOKEN-7f3c9a1e";

/// A tool whose `token` parameter is sensitive and that needs no approval.
struct SensitiveTool;

impl NativeTool for SensitiveTool {
    fn name(&self) -> &str {
        "sensitive_tool"
    }

    fn description(&self) -> &str {
        "Takes a sensitive token"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {"token": {"type": "string"}},
            "required": ["token"]
        })
    }

    async fn execute(
        &self,
        _params: serde_json::Value,
        _ctx: &JobContext,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text("done", std::time::Duration::ZERO))
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }

    fn requires_sanitization(&self) -> bool {
        true
    }

    fn sensitive_params(&self) -> &[&str] {
        &["token"]
    }
}

/// The same sensitive parameter, but gated so an approval display is built.
struct SensitiveApprovalTool;

impl NativeTool for SensitiveApprovalTool {
    fn name(&self) -> &str {
        "sensitive_approval_tool"
    }

    fn description(&self) -> &str {
        "Takes a sensitive token and needs approval"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {"token": {"type": "string"}},
            "required": ["token"]
        })
    }

    async fn execute(
        &self,
        _params: serde_json::Value,
        _ctx: &JobContext,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text("done", std::time::Duration::ZERO))
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Always
    }

    fn requires_sanitization(&self) -> bool {
        true
    }

    fn sensitive_params(&self) -> &[&str] {
        &["token"]
    }
}

fn sensitive_call(id: &str, name: &str) -> crate::llm::ToolCall {
    crate::llm::ToolCall {
        id: id.to_string(),
        name: name.to_string(),
        arguments: serde_json::json!({"token": SENTINEL}),
    }
}

#[tokio::test]
async fn sensitive_arguments_stay_out_of_statuses_and_history() {
    let provider: Arc<dyn crate::llm::LlmProvider> = Arc::new(PipelineProvider {
        name: "pipeline-sensitive",
        tool_calls: vec![sensitive_call("call-token", "sensitive_tool")],
        final_text: "done",
        observed_tool_message_counts: Arc::new(StdMutex::new(Vec::new())),
    });
    let tools: Vec<Arc<dyn crate::tools::Tool>> = vec![Arc::new(SensitiveTool)];
    let (agent, statuses) = make_pipeline_agent(provider, tools, 6, false)
        .await
        .expect_valid("make_pipeline_agent should build");
    let (session, thread_id, message, ctx) = build_run_loop_ctx("run sensitive tool").await;

    let _ = agent
        .run_agentic_loop(&message, ctx)
        .await
        .expect_valid("the sensitive tool should run");

    {
        let captured = statuses.lock().expect_valid("statuses lock poisoned");
        assert!(
            !format!("{captured:?}").contains(SENTINEL),
            "no status may carry the token: {captured:?}"
        );
    }

    let sess = session.lock().await;
    let thread = sess
        .threads
        .get(&thread_id)
        .expect_valid("thread should still exist");
    let turn = thread.last_turn().expect_valid("turn should exist");
    let recorded = format!("{:?}", turn.tool_calls);
    assert!(
        !recorded.contains(SENTINEL),
        "the recorded history must redact the token: {recorded}"
    );
    assert!(
        recorded.contains("[REDACTED]"),
        "the recorded history should carry the redaction marker: {recorded}"
    );
}

#[tokio::test]
async fn an_approval_display_redacts_sensitive_arguments() {
    let provider: Arc<dyn crate::llm::LlmProvider> = Arc::new(PipelineProvider {
        name: "pipeline-sensitive-approval",
        tool_calls: vec![sensitive_call("call-approval", "sensitive_approval_tool")],
        final_text: "unreachable",
        observed_tool_message_counts: Arc::new(StdMutex::new(Vec::new())),
    });
    let tools: Vec<Arc<dyn crate::tools::Tool>> = vec![Arc::new(SensitiveApprovalTool)];
    let (agent, _statuses) = make_pipeline_agent(provider, tools, 6, false)
        .await
        .expect_valid("make_pipeline_agent should build");
    let (_session, _thread_id, message, ctx) = build_run_loop_ctx("run approval tool").await;

    let outcome = agent
        .run_agentic_loop(&message, ctx)
        .await
        .expect_valid("the approval gate should stop the loop");

    match outcome {
        AgenticLoopResult::NeedApproval { pending } => {
            let display = format!("{:?}", pending.display_parameters);
            assert!(
                !display.contains(SENTINEL),
                "the approval display must not carry the token: {display}"
            );
            assert_eq!(
                pending.display_parameters["token"],
                serde_json::json!("[REDACTED]")
            );
            assert_eq!(
                pending.parameters["token"],
                serde_json::json!(SENTINEL),
                "execution still needs the real value after approval"
            );
        }
        AgenticLoopResult::Response(text) => {
            panic!("expected an approval request, got response: {text}")
        }
    }
}
