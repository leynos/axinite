//! Execution stage for chat tool execution.
//!
//! Runs the preflight-approved tool calls, batches them where safe, and
//! captures raw results for the later postflight phase to interpret.

use std::sync::Arc;

use tokio::task::JoinSet;

use crate::agent::dispatcher::delegate::ChatDelegate;
use crate::channels::{ChannelManager, StatusUpdate};
use crate::context::JobContext;
use crate::error::Error;
use crate::safety::SafetyLayer;
use crate::tools::ToolRegistry;
use crate::tools::monty::broker::{BrokerContext, BrokerServices, CallerPolicy};

use super::postflight::check_auth_required;

mod parallel;

mod status;

use parallel::sensitive_refs;
use status::{ToolCompletion, send_tool_completed, send_tool_started};

/// The implementations advertised to the model this iteration, by name.
type AdvertisedTools = std::collections::HashMap<String, std::sync::Arc<dyn crate::tools::Tool>>;

/// Allocate the exec-results buffer and dispatch Phase 2 tool execution.
pub(super) async fn run_phase2(
    delegate: &ChatDelegate<'_>,
    preflight_len: usize,
    runnable: &[(usize, crate::llm::ToolCall)],
    advertised: &AdvertisedTools,
) -> Vec<Option<Result<String, Error>>> {
    let mut exec_results: Vec<Option<Result<String, Error>>> =
        (0..preflight_len).map(|_| None).collect();
    let mut start = 0;
    while start < runnable.len() {
        if runs_alone(&runnable[start].1.name) {
            let batch = &runnable[start..=start];
            run_tool_batch_inline(delegate, batch, &mut exec_results, advertised).await;
            if stops_before_later_calls(&runnable[start], &exec_results) {
                break;
            }
            start += 1;
            continue;
        }

        let mut end = start;
        while end < runnable.len() && !runs_alone(&runnable[end].1.name) {
            end += 1;
        }

        let batch = &runnable[start..end];
        if batch.len() <= 1 {
            run_tool_batch_inline(delegate, batch, &mut exec_results, advertised).await;
        } else {
            run_tool_batch_parallel(delegate, batch, &mut exec_results, advertised).await;
        }
        start = end;
    }
    exec_results
}

/// Whether an authentication barrier call ended the turn.
///
/// A `tool_auth` or `tool_activate` call that now requires authorization
/// stops the batch: later calls were planned against credentials the user has
/// not supplied yet.
fn stops_before_later_calls(
    call: &(usize, crate::llm::ToolCall),
    exec_results: &[Option<Result<String, Error>>],
) -> bool {
    let Some(result) = &exec_results[call.0] else {
        return false;
    };
    is_auth_barrier_tool(&call.1.name) && check_auth_required(&call.1.name, result).is_some()
}

pub(super) fn is_auth_barrier_tool(tool_name: &str) -> bool {
    matches!(tool_name, "tool_auth" | "tool_activate")
}

/// Whether a call must run on its own rather than in a parallel batch.
///
/// `exec_code` builds a caller-issued broker for this specific invocation and
/// starts a child process; running it beside unrelated calls would give the
/// guest authority before the caller's decision is complete.
pub(super) fn runs_alone(tool_name: &str) -> bool {
    is_auth_barrier_tool(tool_name) || tool_name == "exec_code"
}

/// Builds the job context for one call, issuing `exec_code` authority when
/// this is the chat caller.
///
/// The broker is built from the call's own `allowed_tools` argument, the
/// session's current auto-approval snapshot, and the caller's attenuated
/// ceiling: the names skill attenuation left visible this turn. A requested
/// name outside any of those fails here, before the helper starts.
pub(super) async fn prepare_job_context(
    delegate: &ChatDelegate<'_>,
    tc: &crate::llm::ToolCall,
    advertised: &AdvertisedTools,
) -> Result<JobContext, Error> {
    let mut job_ctx = delegate.job_ctx.clone();
    if tc.name != "exec_code" {
        return Ok(job_ctx);
    }
    let names = match crate::tools::monty::allowed_tools(tc.arguments.get("allowed_tools")) {
        Ok(names) => names,
        Err(reason) => {
            return Err(crate::error::ToolError::InvalidParameters {
                name: "exec_code".to_string(),
                reason,
            }
            .into());
        }
    };
    let policy = caller_policy(delegate, advertised).await;
    let services = BrokerServices {
        tools: delegate.agent.tools().clone(),
        safety: delegate.agent.safety().clone(),
        hooks: Some(Arc::clone(delegate.agent.hooks())),
        policy,
    };
    // Only the implementations the model was offered may run here. A name
    // that is no longer registered, or whose implementation was replaced
    // after advertisement, is refused before the helper starts.
    let entries =
        crate::tools::monty::broker::advertised_entries(&services.tools, advertised, &names)
            .await
            .map_err(invalid_exec_code_request)?;
    job_ctx.set_monty_broker(Arc::new(
        BrokerContext::from_entries(services, entries).map_err(invalid_exec_code_request)?,
    ));
    Ok(job_ctx)
}

/// Report a refused authority build as an invalid `exec_code` request.
fn invalid_exec_code_request(error: crate::tools::monty::capabilities::SelectionError) -> Error {
    crate::error::ToolError::InvalidParameters {
        name: "exec_code".to_string(),
        reason: error.to_string(),
    }
    .into()
}

/// Snapshot the caller's authority for one `exec_code` call.
///
/// The ceiling is the set the loop advertised to the model this turn, not a
/// fresh registry query: a tool registered after advertisement was never
/// offered, so it must not become reachable through `exec_code` either.
async fn caller_policy(delegate: &ChatDelegate<'_>, advertised: &AdvertisedTools) -> CallerPolicy {
    let session = delegate.session.lock().await;
    CallerPolicy {
        user_id: delegate.message.user_id.clone(),
        hook_context: "chat".to_string(),
        auto_approved: session.auto_approved_tools.clone(),
        permitted: Some(advertised.keys().cloned().collect()),
    }
}

/// Run a batch of tools inline (sequential execution for small batches).
pub(super) async fn run_tool_batch_inline(
    delegate: &ChatDelegate<'_>,
    runnable: &[(usize, crate::llm::ToolCall)],
    exec_results: &mut [Option<Result<String, Error>>],
    advertised: &AdvertisedTools,
) {
    for (pf_idx, tc) in runnable {
        let result = execute_one_tool(delegate, tc, advertised).await;
        exec_results[*pf_idx] = Some(result);
    }
}

/// Owned snapshot of everything one parallel tool task needs.
///
/// A spawned task cannot borrow from the delegate, so each field is cloned.
struct ParallelToolTask {
    pf_idx: usize,
    tc: crate::llm::ToolCall,
    /// The implementation the model was advertised for this call, if any.
    tool: Option<Arc<dyn crate::tools::Tool>>,
    tools: Arc<ToolRegistry>,
    safety: Arc<SafetyLayer>,
    channels: Arc<ChannelManager>,
    job_ctx: JobContext,
    channel: String,
    metadata: serde_json::Value,
}

impl ParallelToolTask {
    /// Clone the delegate state needed to run `tc` on its own task.
    fn new(
        delegate: &ChatDelegate<'_>,
        pf_idx: usize,
        tc: &crate::llm::ToolCall,
        advertised: &AdvertisedTools,
    ) -> Self {
        Self {
            pf_idx,
            tc: tc.clone(),
            tool: advertised.get(&tc.name).cloned(),
            tools: delegate.agent.tools().clone(),
            safety: delegate.agent.safety().clone(),
            channels: delegate.agent.channels.clone(),
            job_ctx: delegate.job_ctx.clone(),
            channel: delegate.message.channel.clone(),
            metadata: delegate.message.metadata.clone(),
        }
    }

    /// Run the tool, reporting start and completion, and return its slot and result.
    async fn run(self) -> (usize, Result<String, Error>) {
        let _ = self
            .channels
            .send_status(
                &self.channel,
                StatusUpdate::ToolStarted {
                    name: self.tc.name.clone(),
                },
                &self.metadata,
            )
            .await;

        // The advertised implementation is the one that runs, even if the
        // registry changed after the model was offered it. The redaction list
        // comes from that same object.
        let sensitive: Vec<String> = self.tool.as_ref().map_or_else(Vec::new, |tool| {
            tool.sensitive_params()
                .iter()
                .map(|parameter| (*parameter).to_string())
                .collect()
        });
        let result = match self.tool.as_ref() {
            Some(tool) => {
                match crate::tools::execute::verify_pinned(&self.tools, &self.tc.name, tool).await {
                    Ok(()) => {
                        crate::tools::execute::execute_resolved_tool_with_safety(
                            tool.as_ref(),
                            &self.safety,
                            &self.tc.arguments,
                            &self.job_ctx,
                        )
                        .await
                    }
                    Err(error) => Err(error),
                }
            }
            None => Err(crate::error::ToolError::NotFound {
                name: self.tc.name.clone(),
            }
            .into()),
        };

        let sanitized =
            crate::tools::execute::sanitized_status_result(&self.safety, &self.tc.name, &result);
        let sensitive_refs: Vec<&str> = sensitive.iter().map(String::as_str).collect();
        let _ = self
            .channels
            .send_status(
                &self.channel,
                StatusUpdate::tool_completed_with_sensitive(
                    self.tc.name.clone(),
                    &sanitized,
                    &self.tc.arguments,
                    &sensitive_refs,
                ),
                &self.metadata,
            )
            .await;

        (self.pf_idx, result)
    }
}

/// Run a batch of tools in parallel (for large batches).
pub(super) async fn run_tool_batch_parallel(
    delegate: &ChatDelegate<'_>,
    runnable: &[(usize, crate::llm::ToolCall)],
    exec_results: &mut [Option<Result<String, Error>>],
    advertised: &AdvertisedTools,
) {
    let mut join_set = JoinSet::new();
    for (pf_idx, tc) in runnable {
        join_set.spawn(ParallelToolTask::new(delegate, *pf_idx, tc, advertised).run());
    }
    collect_parallel_results(&mut join_set, exec_results).await;
    fill_failed_slots(runnable, exec_results);
}

/// Drain finished tasks into their result slots, logging panics and cancellations.
async fn collect_parallel_results(
    join_set: &mut JoinSet<(usize, Result<String, Error>)>,
    exec_results: &mut [Option<Result<String, Error>>],
) {
    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Ok((pf_idx, result)) => exec_results[pf_idx] = Some(result),
            Err(e) if e.is_panic() => {
                tracing::error!("Chat tool execution task panicked: {}", e);
            }
            Err(e) => tracing::error!("Chat tool execution task cancelled: {}", e),
        }
    }
}

/// Give every slot whose task failed an execution error.
fn fill_failed_slots(
    runnable: &[(usize, crate::llm::ToolCall)],
    exec_results: &mut [Option<Result<String, Error>>],
) {
    for (pf_idx, tc) in runnable.iter() {
        if exec_results[*pf_idx].is_none() {
            tracing::error!(
                tool = %tc.name,
                "Filling failed task slot with error"
            );
            exec_results[*pf_idx] = Some(Err(crate::error::ToolError::ExecutionFailed {
                name: tc.name.clone(),
                reason: "Task failed during execution".to_string(),
            }
            .into()));
        }
    }
}

/// Execute a single tool inline (for small batches).
pub(super) async fn execute_one_tool(
    delegate: &ChatDelegate<'_>,
    tc: &crate::llm::ToolCall,
    advertised: &AdvertisedTools,
) -> Result<String, Error> {
    send_tool_started(delegate, &tc.name).await;
    let tool = advertised.get(&tc.name).cloned();
    let sensitive: Vec<String> = tool.as_ref().map_or_else(Vec::new, |tool| {
        tool.sensitive_params()
            .iter()
            .map(|parameter| (*parameter).to_string())
            .collect()
    });
    let job_ctx = prepare_job_context(delegate, tc, advertised).await?;
    let result = match tool.as_ref() {
        Some(tool) => {
            match crate::tools::execute::verify_pinned(delegate.agent.tools(), &tc.name, tool).await
            {
                Ok(()) => {
                    crate::tools::execute::execute_resolved_tool_with_safety(
                        tool.as_ref(),
                        delegate.agent.safety(),
                        &tc.arguments,
                        &job_ctx,
                    )
                    .await
                }
                Err(error) => Err(error),
            }
        }
        None => Err(crate::error::ToolError::NotFound {
            name: tc.name.clone(),
        }
        .into()),
    };
    send_tool_completed(
        delegate,
        ToolCompletion {
            name: &tc.name,
            result: &result,
            arguments: &tc.arguments,
            sensitive: &sensitive_refs(&sensitive),
        },
    )
    .await;
    result
}
// weave: run 'weave explain src/agent/dispatcher/delegate/tool_exec/execution.rs' for per-hunk detail, 'weave check' to verify your resolution
