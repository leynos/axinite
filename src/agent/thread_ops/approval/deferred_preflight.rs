//! Preflight for deferred tool calls: `BeforeToolCall` hook checks and
//! approval gating before execution.

use std::sync::Arc;

use crate::agent::Agent;
use crate::agent::session::PendingApproval;
use crate::channels::IncomingMessage;
use crate::tools::redact_params;

use super::context::TurnScope;

/// Preflight outcome for a deferred tool call.
pub(super) enum DeferredPreflightOutcome {
    /// Hook rejected the call before execution.
    Rejected(String),
    /// The call is ready to execute.
    Runnable,
}

enum DeferredPreflight {
    Rejected {
        tc: crate::llm::ToolCall,
        msg: String,
    },
    NeedsApproval {
        idx: usize,
        tc: crate::llm::ToolCall,
        tool: Arc<dyn crate::tools::Tool>,
    },
    Runnable {
        tc: crate::llm::ToolCall,
    },
}

struct DeferredToolCallCtx<'a> {
    agent: &'a Agent,
    /// The pending request whose advertised snapshot these calls run from.
    request_id: uuid::Uuid,
    auto_approved: &'a std::collections::HashSet<String>,
    /// The names the loop advertised when the approval was requested. A
    /// deferred call is admitted from this snapshot, never from the live
    /// registry, so a tool registered or un-attenuated after advertisement
    /// cannot run by riding behind an approval.
    permitted: &'a [String],
    message: &'a IncomingMessage,
    idx: usize,
}

struct DeferredHookCtx<'a> {
    agent: &'a Agent,
    message: &'a IncomingMessage,
    original_tc: &'a crate::llm::ToolCall,
    sensitive: &'a [&'a str],
}

fn restore_sensitive_fields(
    obj: &mut serde_json::Map<String, serde_json::Value>,
    original_args: &serde_json::Value,
    sensitive: &[&str],
) {
    for key in sensitive {
        if let Some(orig_val) = original_args.get(*key) {
            obj.insert((*key).to_string(), orig_val.clone());
        }
    }
}

async fn run_before_tool_call_hook_for_deferred(
    ctx: &DeferredHookCtx<'_>,
    tc: &mut crate::llm::ToolCall,
) -> Option<String> {
    let hook_params = redact_params(&tc.arguments, ctx.sensitive);
    let event = crate::hooks::HookEvent::ToolCall {
        tool_name: tc.name.clone(),
        parameters: hook_params,
        user_id: ctx.message.user_id.clone(),
        context: "chat".to_string(),
    };

    match ctx.agent.hooks().run(&event).await {
        Err(crate::hooks::HookError::Rejected { reason }) => {
            Some(format!("Tool call rejected by hook: {}", reason))
        }
        Err(err) => Some(format!("Tool call blocked by hook policy: {}", err)),
        Ok(crate::hooks::HookOutcome::Continue {
            modified: Some(new_params),
        }) => {
            match serde_json::from_str::<serde_json::Value>(&new_params) {
                Ok(mut parsed) => {
                    if let Some(obj) = parsed.as_object_mut() {
                        restore_sensitive_fields(obj, &ctx.original_tc.arguments, ctx.sensitive);
                    }
                    tc.arguments = parsed;
                }
                Err(e) => {
                    tracing::warn!(
                        tool = %tc.name,
                        "Hook returned non-JSON modification for ToolCall, ignoring: {}",
                        e
                    );
                }
            }
            None
        }
        _ => None,
    }
}

fn approval_required_deferred_tool(
    tool: &Arc<dyn crate::tools::Tool>,
    auto_approved: &std::collections::HashSet<String>,
    tc: &crate::llm::ToolCall,
) -> bool {
    use crate::tools::ApprovalRequirement;

    match tool.requires_approval(&tc.arguments) {
        ApprovalRequirement::Never => false,
        ApprovalRequirement::UnlessAutoApproved => !auto_approved.contains(&tc.name),
        ApprovalRequirement::Always => true,
    }
}

async fn classify_deferred_tool_call(
    ctx: &DeferredToolCallCtx<'_>,
    original_tc: &crate::llm::ToolCall,
) -> DeferredPreflight {
    let mut tc = original_tc.clone();
    // Admission comes first: a name the caller was never offered is refused
    // before a hook or the registry can act on it.
    if !ctx.permitted.iter().any(|name| name == &tc.name) {
        let msg = format!(
            "Tool '{}' was not advertised to the model in this turn",
            tc.name
        );
        return DeferredPreflight::Rejected { tc, msg };
    }
    // The implementation the caller was advertised is the one the approval
    // decision, hooks and execution use. A snapshot that no longer holds it
    // is a revoked registration, not a call that needs no approval.
    let tool_opt = ctx.agent.advertised().tool_for(ctx.request_id, &tc.name);
    let sensitive: &[&str] = tool_opt
        .as_ref()
        .map_or(&[], |tool| tool.sensitive_params());

    let hook_ctx = DeferredHookCtx {
        agent: ctx.agent,
        message: ctx.message,
        original_tc,
        sensitive,
    };

    if let Some(msg) = run_before_tool_call_hook_for_deferred(&hook_ctx, &mut tc).await {
        return DeferredPreflight::Rejected { tc, msg };
    }

    let Some(tool) = tool_opt else {
        let msg = format!(
            "the approval's advertised tool snapshot no longer holds {}; re-run the request",
            tc.name
        );
        return DeferredPreflight::Rejected { tc, msg };
    };
    if approval_required_deferred_tool(&tool, ctx.auto_approved, &tc) {
        return DeferredPreflight::NeedsApproval {
            idx: ctx.idx,
            tc,
            tool,
        };
    }

    DeferredPreflight::Runnable { tc }
}

impl Agent {
    /// Preflight deferred tools: collect runnable and find first needing approval.
    pub(super) async fn preflight_deferred_tools(
        &self,
        scope: &TurnScope,
        deferred: &[crate::llm::ToolCall],
        pending: &PendingApproval,
    ) -> (
        Vec<(crate::llm::ToolCall, DeferredPreflightOutcome)>,
        Vec<crate::llm::ToolCall>,
        Option<(usize, crate::llm::ToolCall, Arc<dyn crate::tools::Tool>)>,
    ) {
        // Precompute auto-approved tools to avoid repeated locking
        let auto_approved: std::collections::HashSet<String> = {
            let sess = scope.session.lock().await;
            sess.auto_approved_tools.iter().cloned().collect()
        };

        let mut preflight: Vec<(crate::llm::ToolCall, DeferredPreflightOutcome)> = Vec::new();
        let mut runnable: Vec<crate::llm::ToolCall> = Vec::new();
        let mut approval_needed: Option<(
            usize,
            crate::llm::ToolCall,
            Arc<dyn crate::tools::Tool>,
        )> = None;
        let message = scope.to_message();

        for (idx, original_tc) in deferred.iter().enumerate() {
            let classify_ctx = DeferredToolCallCtx {
                agent: self,
                request_id: pending.request_id,
                auto_approved: &auto_approved,
                permitted: &pending.permitted_tools,
                message: &message,
                idx,
            };

            match classify_deferred_tool_call(&classify_ctx, original_tc).await {
                DeferredPreflight::Rejected { tc, msg } => {
                    preflight.push((tc, DeferredPreflightOutcome::Rejected(msg)));
                }
                DeferredPreflight::NeedsApproval { idx, tc, tool } => {
                    approval_needed = Some((idx, tc, tool));
                    break;
                }
                DeferredPreflight::Runnable { tc } => {
                    preflight.push((tc.clone(), DeferredPreflightOutcome::Runnable));
                    runnable.push(tc);
                }
            }
        }

        (preflight, runnable, approval_needed)
    }
}
