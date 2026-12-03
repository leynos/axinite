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
