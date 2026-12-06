//! Execution of runnable deferred tool calls: inline for a single call,
//! parallel via `JoinSet` for batches.

use std::sync::Arc;

use tokio::task::JoinSet;

use crate::agent::Agent;
use crate::agent::session::PendingApproval;
use crate::channels::StatusUpdate;
use crate::context::JobContext;
use crate::error::Error;

use super::context::MsgEnv;

/// The sensitive parameter names of an advertised implementation.
fn sensitive_params(tool: &dyn crate::tools::Tool) -> Vec<String> {
    tool.sensitive_params()
        .iter()
        .map(|parameter| (*parameter).to_string())
        .collect()
}

/// The refusal for a call whose advertised implementation is gone.
pub(super) fn advertised_missing(name: &str) -> Error {
    crate::error::ToolError::InvalidParameters {
        name: "exec_code".to_string(),
        reason: format!(
            "the approval's advertised tool snapshot no longer holds {name}; re-run the request"
        ),
    }
    .into()
}

/// One deferred call resolved against the advertised snapshot.
struct DeferredCall<'a> {
    tool: Option<Arc<dyn crate::tools::Tool>>,
    tools: &'a crate::tools::ToolRegistry,
    safety: &'a crate::safety::SafetyLayer,
    tc: &'a crate::llm::ToolCall,
    job_ctx: Result<JobContext, Error>,
}

/// Run one deferred call with the advertised implementation.
async fn run_deferred_call(call: DeferredCall<'_>) -> Result<String, Error> {
    let DeferredCall {
        tool,
        tools,
        safety,
        tc,
        job_ctx,
    } = call;
    match (tool.as_ref(), job_ctx) {
        (Some(tool), Ok(job_ctx)) => {
            crate::tools::execute::verify_pinned(tools, &tc.name, tool).await?;
            crate::tools::execute::execute_resolved_tool_with_safety(
                tool.as_ref(),
                safety,
                &tc.arguments,
                &job_ctx,
            )
            .await
        }
        (None, _) => Err(advertised_missing(&tc.name)),
        (_, Err(error)) => Err(error),
    }
}

/// Deferred execution environment.
#[derive(Clone)]
pub(super) struct DeferredEnv<'a> {
    pub(super) job_ctx: JobContext,
    pub(super) env: MsgEnv,
    /// The approval whose continuation is running. It carries the caller's
    /// ceiling and auto-approval snapshot; a deferred `exec_code` call issues
    /// its own authority from them.
    pub(super) pending: &'a PendingApproval,
}

impl Agent {
    /// The job context one deferred call runs with.
    ///
    /// A deferred `exec_code` needs a broker issued for that call: its own
    /// `allowed_tools` decide what the guest may reach, under the ceiling the
    /// pending approval recorded. Reusing the primary call's context would
    /// leave an ordinary-primary batch without a broker, and would hand an
    /// `exec_code` primary's table to a later call that never asked for it.
    async fn deferred_job_context(
        &self,
        exec: &DeferredEnv<'_>,
        tool_name: &str,
        arguments: &serde_json::Value,
    ) -> Result<JobContext, Error> {
        let mut job_ctx = exec.job_ctx.clone();
        // An ordinary deferred tool must not inherit the primary `exec_code`
        // call's broker: authority is issued per call, never carried by the
        // context it happened to be cloned from.
        job_ctx.clear_monty_broker();
        if tool_name == "exec_code" {
            job_ctx.set_monty_broker(Arc::new(
                super::broker::approved_broker(self, &exec.env.user_id, exec.pending, arguments)
                    .await?,
            ));
        }
        Ok(job_ctx)
    }
    /// Run deferred tools inline (single or empty).
    async fn run_deferred_inline(
        &self,
        runnable: &[crate::llm::ToolCall],
        exec: &DeferredEnv<'_>,
    ) -> Vec<(crate::llm::ToolCall, Result<String, Error>)> {
        let mut results = Vec::new();
        for tc in runnable {
            let _ = self
                .channels
                .send_status(
                    &exec.env.channel,
                    StatusUpdate::ToolStarted {
                        name: tc.name.clone(),
                    },
                    &exec.env.metadata,
                )
                .await;

            // The advertised implementation is the one that runs, and its
            // sensitive list is captured before execution.
            let tool = self
                .advertised()
                .tool_for(exec.pending.request_id, &tc.name);
            let sensitive = tool
                .as_ref()
                .map_or_else(Vec::new, |tool| sensitive_params(tool.as_ref()));
            let result = match (
                tool.as_ref(),
                self.deferred_job_context(exec, &tc.name, &tc.arguments)
                    .await,
            ) {
                (Some(tool), Ok(job_ctx)) => {
                    match crate::tools::execute::verify_pinned(self.tools(), &tc.name, tool).await {
                        Ok(()) => {
                            crate::tools::execute::execute_resolved_tool_with_safety(
                                tool.as_ref(),
                                self.safety(),
                                &tc.arguments,
                                &job_ctx,
                            )
                            .await
                        }
                        Err(error) => Err(error),
                    }
                }
                (None, _) => Err(advertised_missing(&tc.name)),
                (_, Err(error)) => Err(error),
            };

            let sanitized =
                crate::tools::execute::sanitized_status_result(self.safety(), &tc.name, &result);
            let sensitive_refs: Vec<&str> = sensitive.iter().map(String::as_str).collect();
            let _ = self
                .channels
                .send_status(
                    &exec.env.channel,
                    StatusUpdate::tool_completed_with_sensitive(
                        tc.name.clone(),
                        &sanitized,
                        &tc.arguments,
                        &sensitive_refs,
                    ),
                    &exec.env.metadata,
                )
                .await;

            results.push((tc.clone(), result));
        }
        results
    }

    /// Collect and reorder parallel results.
    async fn collect_and_reorder_parallel_results(
        &self,
        mut join_set: JoinSet<(usize, crate::llm::ToolCall, Result<String, Error>)>,
        runnable: &[crate::llm::ToolCall],
    ) -> Vec<(crate::llm::ToolCall, Result<String, Error>)> {
        let mut ordered: Vec<Option<(crate::llm::ToolCall, Result<String, Error>)>> =
            (0..runnable.len()).map(|_| None).collect();
        while let Some(join_result) = join_set.join_next().await {
            match join_result {
                Ok((idx, tc, result)) => {
                    ordered[idx] = Some((tc, result));
                }
                Err(e) => {
                    if e.is_panic() {
                        tracing::error!("Deferred tool execution task panicked: {}", e);
                    } else {
                        tracing::error!("Deferred tool execution task cancelled: {}", e);
                    }
                }
            }
        }

        // Fill panicked slots with error results
        ordered
            .into_iter()
            .enumerate()
            .map(|(i, opt)| {
                opt.unwrap_or_else(|| {
                    let tc = runnable[i].clone();
                    let err: Error = crate::error::ToolError::ExecutionFailed {
                        name: tc.name.clone(),
                        reason: "Task failed during execution".to_string(),
                    }
                    .into();
                    (tc, Err(err))
                })
            })
            .collect()
    }

    /// Run deferred tools in parallel via JoinSet.
    async fn run_deferred_parallel(
        &self,
        runnable: &[crate::llm::ToolCall],
        exec: &DeferredEnv<'_>,
    ) -> Vec<(crate::llm::ToolCall, Result<String, Error>)> {
        let mut join_set = JoinSet::new();

        for (idx, tc) in runnable.iter().cloned().enumerate() {
            let tool = self
                .advertised()
                .tool_for(exec.pending.request_id, &tc.name);
            let safety = self.safety().clone();
            let tools = self.tools().clone();
            let channels = self.channels.clone();
            // Authority is issued before the task is spawned: it borrows the
            // agent, which a `'static` task cannot.
            let job_ctx = self
                .deferred_job_context(exec, &tc.name, &tc.arguments)
                .await;
            let env = exec.env.clone();
            join_set.spawn(async move {
                let _ = channels
                    .send_status(
                        &env.channel,
                        StatusUpdate::ToolStarted {
                            name: tc.name.clone(),
                        },
                        &env.metadata,
                    )
                    .await;

                let sensitive = tool
                    .as_ref()
                    .map_or_else(Vec::new, |tool| sensitive_params(tool.as_ref()));

                let result = run_deferred_call(DeferredCall {
                    tool,
                    tools: &tools,
                    safety: &safety,
                    tc: &tc,
                    job_ctx,
                })
                .await;

                let sanitized =
                    crate::tools::execute::sanitized_status_result(&safety, &tc.name, &result);
                let sensitive_refs: Vec<&str> = sensitive.iter().map(String::as_str).collect();
                let _ = channels
                    .send_status(
                        &env.channel,
                        StatusUpdate::tool_completed_with_sensitive(
                            tc.name.clone(),
                            &sanitized,
                            &tc.arguments,
                            &sensitive_refs,
                        ),
                        &env.metadata,
                    )
                    .await;

                (idx, tc, result)
            });
        }

        self.collect_and_reorder_parallel_results(join_set, runnable)
            .await
    }

    /// Execute runnable deferred tools (inline for ≤1, JoinSet for >1).
    pub(super) async fn execute_runnable_deferred(
        &self,
        runnable: &[crate::llm::ToolCall],
        exec: &DeferredEnv<'_>,
    ) -> Vec<(crate::llm::ToolCall, Result<String, Error>)> {
        if runnable.is_empty() {
            return Vec::new();
        }
        if runnable.len() == 1 {
            return self.run_deferred_inline(runnable, exec).await;
        }
        self.run_deferred_parallel(runnable, exec).await
    }
}

#[cfg(all(test, feature = "libsql"))]
mod tests;
