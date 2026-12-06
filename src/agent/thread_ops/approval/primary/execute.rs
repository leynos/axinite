//! Building an approved call's context and executing its primary tool.

use super::*;

impl Agent {
    /// Build JobContext for approval execution.
    ///
    /// `exec_code` needs the same broker after approval that the dispatcher
    /// would have issued before it: the pending call carries the caller's
    /// attenuated ceiling and auto-approval snapshot, so the continuation
    /// rebuilds the authority from them rather than running with none. Outer
    /// approval still does not authorize a nested tool.
    pub(crate) async fn build_job_context_for_approval(
        &self,
        env: &MsgEnv,
        pending: &PendingApproval,
    ) -> Result<JobContext, Error> {
        let mut job_ctx = JobContext::with_user(&env.user_id, "chat", "Interactive chat session");
        job_ctx.http_interceptor = self.deps.http_interceptor.clone();
        // Prefer a valid timezone from the approval message, fall back to the
        // resolved timezone stored when the approval was originally requested.
        let tz_candidate = env
            .timezone
            .as_deref()
            .filter(|tz| crate::timezone::parse_timezone(tz).is_some())
            .or(pending.user_timezone.as_deref());
        if let Some(tz) = tz_candidate {
            job_ctx.user_timezone = tz.to_string();
        }
        if pending.tool_name == "exec_code" {
            job_ctx.set_monty_broker(Arc::new(
                super::super::broker::approved_broker(
                    self,
                    &env.user_id,
                    pending,
                    &pending.parameters,
                )
                .await?,
            ));
        }
        Ok(job_ctx)
    }

    /// Execute primary tool and send notifications.
    pub(crate) async fn execute_primary_tool_and_notify(
        &self,
        env: &MsgEnv,
        pending: &PendingApproval,
        job_ctx: &JobContext,
    ) -> (Result<String, Error>, Option<Arc<dyn crate::tools::Tool>>) {
        let _ = self
            .channels
            .send_status(
                &env.channel,
                StatusUpdate::ToolStarted {
                    name: pending.tool_name.clone(),
                },
                &env.metadata,
            )
            .await;

        // The continuation runs the implementation the caller was advertised
        // for this pending request, not a later registration.
        let tool = self
            .advertised()
            .tool_for(pending.request_id, &pending.tool_name);
        let tool_result = match tool.as_ref() {
            Some(tool) => {
                crate::tools::execute::execute_resolved_tool_with_safety(
                    tool.as_ref(),
                    self.safety(),
                    &pending.parameters,
                    job_ctx,
                )
                .await
            }
            None => Err(super::super::deferred_exec::advertised_missing(
                &pending.tool_name,
            )),
        };
        let tool_ref = tool;
        // Status is a display sink: the tool's own message can quote the data
        // it was given.
        let sanitized = crate::tools::execute::sanitized_status_result(
            self.safety(),
            &pending.tool_name,
            &tool_result,
        );
        let _ = self
            .channels
            .send_status(
                &env.channel,
                StatusUpdate::tool_completed(
                    pending.tool_name.clone(),
                    &sanitized,
                    &pending.display_parameters,
                    tool_ref.as_deref(),
                ),
                &env.metadata,
            )
            .await;

        // Process tool result through safety pipeline for preview
        let processed_preview = if let Ok(ref _output) = tool_result {
            let (processed, _) = crate::tools::execute::process_tool_result(
                self.safety(),
                &pending.tool_name,
                &pending.tool_call_id,
                &tool_result,
            );
            processed
        } else {
            String::new()
        };

        if !processed_preview.is_empty() {
            let preview = crate::agent::dispatcher::truncate_for_preview(
                &processed_preview,
                crate::agent::dispatcher::PREVIEW_MAX_CHARS,
            );
            let _ = self
                .channels
                .send_status(
                    &env.channel,
                    StatusUpdate::ToolResult {
                        name: pending.tool_name.clone(),
                        preview,
                    },
                    &env.metadata,
                )
                .await;
        }

        (tool_result, tool_ref)
    }
}
