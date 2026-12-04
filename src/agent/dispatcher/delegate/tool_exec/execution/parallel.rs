//! One parallel call from a batch: announce, execute and report.

use super::*;

/// Everything one parallel call needs after the delegate has been borrowed.
pub(super) struct ParallelCall {
    pub(super) tools: Arc<ToolRegistry>,
    pub(super) safety: Arc<SafetyLayer>,
    pub(super) channels: Arc<crate::channels::ChannelManager>,
    pub(super) job_ctx: JobContext,
    pub(super) channel: String,
    pub(super) metadata: serde_json::Value,
}

/// The sensitive parameter names of `name`, captured before it runs.
pub(super) async fn sensitive_params_of(tools: &ToolRegistry, name: &str) -> Vec<String> {
    tools.get(name).await.map_or_else(Vec::new, |tool| {
        tool.sensitive_params()
            .iter()
            .map(|parameter| (*parameter).to_string())
            .collect()
    })
}

/// Borrow a captured sensitive-parameter list for a status update.
pub(super) fn sensitive_refs(sensitive: &[String]) -> Vec<&str> {
    sensitive.iter().map(String::as_str).collect()
}

/// Announces, executes and reports one call from a parallel batch.
///
/// The status sinks here are the same as the inline path's: the started
/// event, then the completion with a sanitized result. Keeping the body out
/// of the spawn loop leaves the batching logic readable on its own.
pub(super) async fn run_parallel_call(
    context: ParallelCall,
    tc: crate::llm::ToolCall,
) -> Result<String, Error> {
    let ParallelCall {
        tools,
        safety,
        channels,
        job_ctx,
        channel,
        metadata,
    } = context;

    let _ = channels
        .send_status(
            &channel,
            StatusUpdate::ToolStarted {
                name: tc.name.clone(),
            },
            &metadata,
        )
        .await;

    // Captured before execution: a registry change during the run must not
    // leave the completion without the redaction list.
    let sensitive = sensitive_params_of(&tools, &tc.name).await;
    let result = execute_chat_tool_standalone(
        &tools,
        &safety,
        &ToolCallSpec {
            name: &tc.name,
            params: &tc.arguments,
        },
        &job_ctx,
    )
    .await;

    let sanitized = crate::tools::execute::sanitized_status_result(&safety, &tc.name, &result);
    let _ = channels
        .send_status(
            &channel,
            StatusUpdate::tool_completed_with_sensitive(
                tc.name.clone(),
                &sanitized,
                &tc.arguments,
                &sensitive_refs(&sensitive),
            ),
            &metadata,
        )
        .await;

    result
}
