//! Tool execution logic for the chat delegate.
//!
//! Splits the 3-phase tool execution pipeline into cohesive submodules:
//! preflight, execution, postflight, and recording.

pub mod execution;
pub mod postflight;
pub mod preflight;
pub mod recording;

use uuid::Uuid;

use crate::agent::dispatcher::delegate::ChatDelegate;
use crate::agent::session::PendingApproval;
use crate::channels::StatusUpdate;
use crate::error::Error;
use crate::llm::{ChatMessage, ReasoningContext};

/// The batch facts an approval request is built from.
struct PendingRequest<'a> {
    candidate: preflight::ApprovalCandidate,
    tool_calls: &'a [crate::llm::ToolCall],
    reason_ctx: &'a ReasoningContext,
    advertised: &'a std::collections::HashSet<String>,
}

async fn build_pending_approval(
    delegate: &ChatDelegate<'_>,
    request: PendingRequest<'_>,
) -> PendingApproval {
    let PendingRequest {
        candidate,
        tool_calls,
        reason_ctx,
        advertised,
    } = request;
    let display_params = crate::tools::redact_params(
        &candidate.tool_call.arguments,
        candidate.tool.sensitive_params(),
    );
    let permitted_tools = advertised.iter().cloned().collect();
    let auto_approved_tools = {
        let session = delegate.session.lock().await;
        session.auto_approved_tools.iter().cloned().collect()
    };
    PendingApproval {
        request_id: Uuid::new_v4(),
        tool_name: candidate.tool_call.name.clone(),
        parameters: candidate.tool_call.arguments.clone(),
        display_parameters: display_params,
        description: candidate.tool.description().to_string(),
        tool_call_id: candidate.tool_call.id.clone(),
        context_messages: reason_ctx.messages.clone(),
        deferred_tool_calls: tool_calls[candidate.idx + 1..].to_vec(),
        user_timezone: Some(delegate.user_tz.name().to_string()),
        permitted_tools,
        auto_approved_tools,
    }
}

/// Execute tool calls with 3-phase pipeline (preflight → execution → post-flight).
pub(crate) async fn execute_tool_calls(
    delegate: &ChatDelegate<'_>,
    tool_calls: Vec<crate::llm::ToolCall>,
    content: Option<String>,
    reason_ctx: &mut ReasoningContext,
) -> Result<Option<crate::agent::agentic_loop::LoopOutcome>, Error> {
    use crate::agent::agentic_loop::LoopOutcome;

    // The set the loop advertised to the model this iteration. Every later
    // admission decision for this batch — preflight, `exec_code` authority and
    // an approval's carried ceiling — is taken from this snapshot rather than a
    // fresh registry query, so a tool registered after advertisement cannot be
    // reached by a call the model was never offered.
    let advertised: std::collections::HashSet<String> = reason_ctx
        .available_tools
        .iter()
        .map(|definition| definition.name.clone())
        .collect();

    // Phase 1: run preflight (hooks, approval checks) FIRST so mutated
    // arguments are available before we commit anything to context or history.
    let (batch, approval_needed) =
        preflight::group_tool_calls(delegate, &tool_calls, &advertised).await?;
    let preflight::ToolBatch {
        preflight,
        runnable,
    } = batch;

    let mut effective_tool_calls: Vec<crate::llm::ToolCall> =
        preflight.iter().map(|(tc, _)| tc.clone()).collect();
    if let Some(ref candidate) = approval_needed {
        effective_tool_calls.push(candidate.tool_call.clone());
    }

    reason_ctx
        .messages
        .push(ChatMessage::assistant_with_tool_calls(
            content,
            effective_tool_calls.clone(),
        ));

    let _ = delegate
        .agent
        .channels
        .send_status(
            &delegate.message.channel,
            StatusUpdate::Thinking(format!("Executing {} tool(s)...", tool_calls.len())),
            &delegate.message.metadata,
        )
        .await;

    recording::record_redacted_tool_calls(delegate, &effective_tool_calls).await;

    let mut exec_results =
        execution::run_phase2(delegate, preflight.len(), &runnable, &advertised).await;
    let deferred_auth =
        postflight::run_postflight(delegate, preflight, &mut exec_results, reason_ctx).await;

    if let Some(instructions) = deferred_auth {
        return Ok(Some(LoopOutcome::Response(instructions)));
    }

    if let Some(candidate) = approval_needed {
        let pending = build_pending_approval(
            delegate,
            PendingRequest {
                candidate,
                tool_calls: &tool_calls,
                reason_ctx,
                advertised: &advertised,
            },
        )
        .await;
        return Ok(Some(LoopOutcome::NeedApproval(Box::new(pending))));
    }

    Ok(None)
}

#[cfg(test)]
mod tests;
