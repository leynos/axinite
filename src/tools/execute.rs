//! Shared tool execution pipeline.
//!
//! Provides a single implementation of the validate → timeout → execute → serialize
//! pipeline used by all agentic loop consumers (chat, job, container) and the
//! scheduler's subtask execution.

use std::sync::Arc;

use crate::context::JobContext;
use crate::error::Error;
use crate::llm::ChatMessage;
use crate::safety::SafetyLayer;
use crate::tools::{ToolOutput, ToolRegistry, redact_params};

/// Execute a tool with safety checks: lookup → validate → timeout → execute → serialize.
///
/// This is the single canonical implementation of tool execution. All consumers
/// (chat dispatcher, job worker, container runtime, scheduler subtasks) use this
/// function instead of maintaining their own copies.
///
/// # Parameters
///
/// - `tools`: the registry the name is resolved against.
/// - `safety`: the layer every output is routed through.
/// - `tool_name`: the registered name to look up and execute.
/// - `params`: the arguments. The shared safety validation applies; the
///   tool's own parameter schema is not consulted, so a caller that needs
///   schema validation (the Monty broker) applies it before this call.
/// - `job_ctx`: the caller and job the tool runs for.
///
/// # Returns
///
/// The serialized tool output.
///
/// # Errors
///
/// Returns a not-found error for an unregistered name, and any safety,
/// timeout, execution or serialization error the tool produces. The error text
/// is the tool's own and has not been sanitized; callers that expose it outside
/// the model's channel must pass it through [`sanitized_status_result`].
pub async fn execute_tool_with_safety(
    tools: &ToolRegistry,
    safety: &SafetyLayer,
    tool_name: &str,
    params: &serde_json::Value,
    job_ctx: &JobContext,
) -> Result<String, Error> {
    let tool = tools
        .get(tool_name)
        .await
        .ok_or_else(|| crate::error::ToolError::NotFound {
            name: tool_name.to_string(),
        })?;

    execute_resolved_tool_with_safety(tool.as_ref(), safety, params, job_ctx).await
}

/// Execute an already-resolved tool with safety checks.
///
/// This is the shared pipeline used by both ordinary name lookup and the
/// Monty broker: validate → timeout → execute → serialize. The broker resolves
/// and pins the tool identity before calling it, so this function never
/// consults the registry.
///
/// # Parameters
///
/// - `tool`: the resolved implementation to run.
/// - `safety`: the layer the parameters and output are routed through.
/// - `params`: the arguments. The shared safety validation applies; the
///   tool's own parameter schema is not consulted, so a caller that needs
///   schema validation (the Monty broker) applies it before this call.
/// - `job_ctx`: the caller and job the tool runs for.
///
/// # Returns
///
/// The serialized tool output.
///
/// # Errors
///
/// Returns any validation, timeout, execution or serialization error. The
/// error text is sanitized before it is traced but is returned unsanitized, so
/// a caller that surfaces it to a status sink must sanitize it again.
pub async fn execute_resolved_tool_with_safety(
    tool: &dyn crate::tools::Tool,
    safety: &SafetyLayer,
    params: &serde_json::Value,
    job_ctx: &JobContext,
) -> Result<String, Error> {
    let tool_name = tool.name().to_string();
    validate_params(safety, params, &tool_name)?;

    let safe_params = redact_params(params, tool.sensitive_params());
    tracing::debug!(
        tool = %tool_name,
        params = %safe_params,
        "Tool call started"
    );

    // Execute with per-tool timeout
    let timeout = tool.execution_timeout();
    let start = std::time::Instant::now();
    let result = tokio::time::timeout(timeout, async {
        tool.execute(params.clone(), job_ctx).await
    })
    .await;
    let timing = Timing {
        tool_name: tool_name.clone(),
        elapsed: start.elapsed(),
        timeout,
    };
    trace_outcome(safety, &timing, &result);

    let result = result
        .map_err(|_| crate::error::ToolError::Timeout {
            name: tool_name.clone(),
            timeout,
        })?
        .map_err(|e| crate::error::ToolError::ExecutionFailed {
            name: tool_name.clone(),
            reason: e.to_string(),
        })?;

    serde_json::to_string_pretty(&result.result).map_err(|e| {
        crate::error::ToolError::ExecutionFailed {
            name: tool_name.clone(),
            reason: format!("Failed to serialize result: {}", e),
        }
        .into()
    })
}

/// Refuse a call whose parameters the validator rejects.
fn validate_params(
    safety: &SafetyLayer,
    params: &serde_json::Value,
    tool_name: &str,
) -> Result<(), Error> {
    let validation = safety.validator().validate_tool_params(params);
    if validation.is_valid {
        return Ok(());
    }
    let details = validation
        .errors
        .iter()
        .map(|e| format!("{}: {}", e.field, e.message))
        .collect::<Vec<_>>()
        .join("; ");
    Err(crate::error::ToolError::InvalidParameters {
        name: tool_name.to_string(),
        reason: format!("Invalid tool parameters: {}", details),
    }
    .into())
}

/// One call's timing, for the trace line that records how it ended.
struct Timing {
    tool_name: String,
    elapsed: std::time::Duration,
    timeout: std::time::Duration,
}

/// Trace how one call ended, sanitizing a tool error before it is logged.
fn trace_outcome<E: std::fmt::Display>(
    safety: &SafetyLayer,
    timing: &Timing,
    result: &Result<Result<ToolOutput, E>, tokio::time::error::Elapsed>,
) {
    let Timing {
        tool_name,
        elapsed,
        timeout,
    } = timing;
    match result {
        Ok(Ok(output)) => {
            let result_size = serde_json::to_string(&output.result)
                .map(|s| s.len())
                .unwrap_or(0);
            tracing::debug!(
                tool = %tool_name,
                elapsed_ms = elapsed.as_millis() as u64,
                result_size_bytes = result_size,
                "Tool call succeeded"
            );
        }
        Ok(Err(error)) => {
            // The tool's own message may quote external data or a secret it
            // was given. Sanitize before it reaches the log, not only before
            // it reaches the model.
            let sanitized = safety.sanitize_tool_output(tool_name, &error.to_string());
            tracing::debug!(
                tool = %tool_name,
                elapsed_ms = elapsed.as_millis() as u64,
                error = %sanitized.content,
                "Tool call failed"
            );
        }
        Err(_) => {
            tracing::debug!(
                tool = %tool_name,
                elapsed_ms = elapsed.as_millis() as u64,
                timeout_secs = timeout.as_secs(),
                "Tool call timed out"
            );
        }
    }
}

/// Rewrite a tool result's error text through the safety layer.
///
/// Status updates and logs are display sinks: a tool's own message can quote
/// the data it was given, and for `exec_code` that text is guest-controlled.
/// Callers that surface a result outside the model's channel use this so the
/// redaction happens once, identically, on every path.
///
/// # Parameters
///
/// - `safety`: the layer the error text is sanitized through.
/// - `tool_name`: the tool the result belongs to.
/// - `result`: the outcome to rewrite.
///
/// # Returns
///
/// The original output for a success; a sanitized execution failure for an
/// error.
///
/// # Errors
///
/// This function never fails on behalf of a successful result: it returns
/// `Ok`. An input error is reported as an `Err` carrying the sanitized text.
pub fn sanitized_status_result(
    safety: &SafetyLayer,
    tool_name: &str,
    result: &Result<String, Error>,
) -> Result<String, Error> {
    match result {
        Ok(output) => Ok(output.clone()),
        Err(error) => Err(crate::error::ToolError::ExecutionFailed {
            name: tool_name.to_string(),
            reason: safety
                .sanitize_tool_output(tool_name, &error.to_string())
                .content,
        }
        .into()),
    }
}

/// Process a tool result into a `ChatMessage::tool_result` with safety sanitization.
///
/// On success: sanitize → wrap → ChatMessage::tool_result.
/// On error: format error → sanitize → wrap → ChatMessage::tool_result.
///
/// Error content is routed through the same safety pipeline as success content
/// to ensure consistent handling between live execution and reconstructed history.
///
/// Returns the content string and the ChatMessage.
pub fn process_tool_result(
    safety: &SafetyLayer,
    tool_name: &str,
    tool_call_id: &str,
    result: &Result<String, impl std::fmt::Display>,
) -> (String, ChatMessage) {
    let content = match result {
        Ok(output) => {
            let sanitized = safety.sanitize_tool_output(tool_name, output);
            safety.wrap_for_llm(tool_name, &sanitized.content, sanitized.was_modified)
        }
        Err(e) => {
            let raw = format!("Error: {e}");
            let sanitized = safety.sanitize_tool_output(tool_name, &raw);
            safety.wrap_for_llm(tool_name, &sanitized.content, sanitized.was_modified)
        }
    };
    let message = ChatMessage::tool_result(tool_call_id, tool_name, content.clone());
    (content, message)
}

/// Execute a tool with safety checks, returning a string error (for container runtime).
///
/// This is a thin wrapper around `execute_tool_with_safety` that converts
/// `Error` to `String` for the container runtime's simpler error model.
pub async fn execute_tool_simple(
    tools: &ToolRegistry,
    safety: &SafetyLayer,
    tool_name: &str,
    params: &serde_json::Value,
    job_ctx: &JobContext,
) -> Result<String, String> {
    execute_tool_with_safety(tools, safety, tool_name, params, job_ctx)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;

/// Remove a call's sensitive parameter values from display text.
///
/// A status preview must not repeat a value the caller marked sensitive, even
/// when the tool itself echoed it. Values shorter than four characters cannot
/// be replaced without mangling ordinary prose, so the preview is withheld
/// (`None`) when one is present.
pub fn preview_without_sensitive_values(
    text: &str,
    params: &serde_json::Value,
    sensitive: &[&str],
) -> Option<String> {
    let values = sensitive_values(params, sensitive);
    if values.iter().any(|value| is_unredactable(value)) {
        return None;
    }
    Some(redact_values(text, &values))
}

/// Every scalar leaf of the named sensitive parameters.
fn sensitive_values(params: &serde_json::Value, sensitive: &[&str]) -> Vec<String> {
    let mut values = Vec::new();
    for name in sensitive {
        if let Some(value) = params.get(*name) {
            collect_sensitive_leaves(value, &mut values);
        }
    }
    values
}

/// Whether a value is too short to replace without mangling ordinary prose.
fn is_unredactable(value: &str) -> bool {
    !value.is_empty() && value.len() < 4
}

/// Replace every non-empty value in `values` with a redaction marker.
fn redact_values(text: &str, values: &[String]) -> String {
    values
        .iter()
        .filter(|value| !value.is_empty())
        .fold(text.to_string(), |clean, value| {
            clean.replace(value.as_str(), "[REDACTED]")
        })
}

/// Collect the scalar leaves of one sensitive parameter.
fn collect_sensitive_leaves(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(text) => out.push(text.clone()),
        serde_json::Value::Array(items) => {
            items
                .iter()
                .for_each(|item| collect_sensitive_leaves(item, out));
        }
        serde_json::Value::Object(map) => {
            map.values()
                .for_each(|item| collect_sensitive_leaves(item, out));
        }
        serde_json::Value::Number(number) => out.push(number.to_string()),
        serde_json::Value::Bool(flag) => out.push(flag.to_string()),
        serde_json::Value::Null => {}
    }
}

/// Refuse a call whose advertised implementation is no longer the live one.
///
/// The dispatcher and the approval continuations may only run the object the
/// model was offered. A registration removed or replaced after advertisement
/// is refused, so neither the stale object nor its replacement runs.
///
/// # Errors
///
/// Returns an invalid-parameter error naming the removed or replaced tool.
pub async fn verify_pinned(
    tools: &ToolRegistry,
    name: &str,
    advertised: &Arc<dyn crate::tools::Tool>,
) -> Result<(), Error> {
    match tools.get(name).await {
        Some(current) if Arc::ptr_eq(&current, advertised) => Ok(()),
        Some(_) => Err(crate::error::ToolError::InvalidParameters {
            name: name.to_string(),
            reason: "the tool was replaced after it was advertised; re-run the request".to_string(),
        }
        .into()),
        None => Err(crate::error::ToolError::InvalidParameters {
            name: name.to_string(),
            reason: "the tool was removed after it was advertised; re-run the request".to_string(),
        }
        .into()),
    }
}
