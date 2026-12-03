//! Execution of runnable deferred tool calls: inline for a single call,
//! parallel via `JoinSet` for batches.

use std::sync::Arc;

use tokio::task::JoinSet;

use crate::agent::Agent;
use crate::agent::dispatcher::{ChatToolRequest, execute_chat_tool_standalone};
use crate::agent::session::PendingApproval;
use crate::channels::StatusUpdate;
use crate::context::JobContext;
use crate::error::Error;

use super::context::MsgEnv;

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
        if tool_name == "exec_code" {
            job_ctx.broker = Some(Arc::new(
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

            let result = match self
                .deferred_job_context(exec, &tc.name, &tc.arguments)
                .await
            {
                Ok(job_ctx) => {
                    self.execute_chat_tool(&tc.name, &tc.arguments, &job_ctx)
                        .await
                }
                Err(error) => Err(error),
            };

            let deferred_tool = self.tools().get(&tc.name).await;
            let sanitized =
                crate::tools::execute::sanitized_status_result(self.safety(), &tc.name, &result);
            let _ = self
                .channels
                .send_status(
                    &exec.env.channel,
                    StatusUpdate::tool_completed(
                        tc.name.clone(),
                        &sanitized,
                        &tc.arguments,
                        deferred_tool.as_deref(),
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
            let tools = self.tools().clone();
            let safety = self.safety().clone();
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

                let result = match job_ctx {
                    Ok(job_ctx) => {
                        execute_chat_tool_standalone(
                            &tools,
                            &safety,
                            &ChatToolRequest {
                                tool_name: &tc.name,
                                params: &tc.arguments,
                            },
                            &job_ctx,
                        )
                        .await
                    }
                    Err(error) => Err(error),
                };

                let par_tool = tools.get(&tc.name).await;
                let sanitized =
                    crate::tools::execute::sanitized_status_result(&safety, &tc.name, &result);
                let _ = channels
                    .send_status(
                        &env.channel,
                        StatusUpdate::tool_completed(
                            tc.name.clone(),
                            &sanitized,
                            &tc.arguments,
                            par_tool.as_deref(),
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

#[cfg(test)]
mod tests {
    //! Deferred authority issuance.
    //!
    //! Each deferred `exec_code` call issues authority for itself, under the
    //! ceiling the pending approval recorded. Two calls in one batch must not
    //! see each other's table, and an ordinary deferred tool carries no broker.

    use std::sync::Arc;

    use pretty_assertions::assert_eq;
    use uuid::Uuid;

    use super::*;
    use crate::agent::cost_guard::{CostGuard, CostGuardConfig};
    use crate::agent::{AgentDeps, SessionManager};
    use crate::channels::ChannelManager;
    use crate::config::{AgentConfig, SafetyConfig, SkillsConfig};
    use crate::hooks::HookRegistry;
    use crate::llm::LlmProvider;
    use crate::safety::SafetyLayer;
    use crate::testing::StubLlm;
    use crate::tools::{
        ApprovalRequirement, Tool, ToolError, ToolFuture, ToolOutput, ToolRegistry,
    };

    struct NamedTool(&'static str);

    impl Tool for NamedTool {
        fn name(&self) -> &str {
            self.0
        }

        fn description(&self) -> &str {
            "deferred authority test tool"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object", "properties": {}})
        }

        fn execute<'a>(
            &'a self,
            _params: serde_json::Value,
            _ctx: &'a JobContext,
        ) -> ToolFuture<'a, Result<ToolOutput, ToolError>> {
            Box::pin(async move { Ok(ToolOutput::text("ok", std::time::Duration::ZERO)) })
        }

        fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
            ApprovalRequirement::Never
        }
    }

    /// Records whether the context each `exec_code` call receives carries a
    /// broker. Registered under the real tool name so the execution path runs
    /// end to end without starting a helper.
    struct BrokerProbe {
        seen: Arc<std::sync::Mutex<Vec<bool>>>,
    }

    impl Tool for BrokerProbe {
        fn name(&self) -> &str {
            "exec_code"
        }

        fn description(&self) -> &str {
            "records whether deferred authority reached the tool"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({
                "type": "object",
                "properties": {"allowed_tools": {"type": "array"}}
            })
        }

        fn execute<'a>(
            &'a self,
            _params: serde_json::Value,
            ctx: &'a JobContext,
        ) -> ToolFuture<'a, Result<ToolOutput, ToolError>> {
            Box::pin(async move {
                self.seen
                    .lock()
                    .expect("probe lock")
                    .push(ctx.broker.is_some());
                Ok(ToolOutput::text("probed", std::time::Duration::ZERO))
            })
        }

        fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
            ApprovalRequirement::Never
        }
    }

    async fn make_agent() -> Agent {
        make_agent_with(None).await
    }

    async fn make_agent_with(extra: Option<Arc<dyn Tool>>) -> Agent {
        let tools = Arc::new(ToolRegistry::new());
        for name in ["alpha", "beta"] {
            assert!(tools.register(Arc::new(NamedTool(name))).await);
        }
        if let Some(tool) = extra {
            // `exec_code` is a protected built-in name, which `register`
            // refuses to a dynamic tool; the startup path accepts it.
            tools.register_sync(tool);
        }
        let deps = AgentDeps {
            store: None,
            llm: Arc::new(StubLlm::new("ok")) as Arc<dyn LlmProvider>,
            cheap_llm: None,
            safety: Arc::new(SafetyLayer::new(&SafetyConfig {
                max_output_length: 100_000,
                injection_check_enabled: false,
            })),
            tools,
            workspace: None,
            extension_manager: None,
            skill_registry: None,
            skill_catalog: None,
            skills_config: SkillsConfig::default(),
            hooks: Arc::new(HookRegistry::new()),
            cost_guard: Arc::new(CostGuard::new(CostGuardConfig::default())),
            sse_tx: None,
            http_interceptor: None,
            transcription: None,
            document_extraction: None,
        };
        Agent::new(
            AgentConfig::for_testing(),
            deps,
            Arc::new(ChannelManager::new()),
            None,
            None,
            None,
            None,
            Some(Arc::new(SessionManager::new())),
        )
    }

    fn pending() -> PendingApproval {
        PendingApproval {
            request_id: Uuid::new_v4(),
            tool_name: "deferred_tool".to_string(),
            parameters: serde_json::json!({}),
            display_parameters: serde_json::json!({}),
            description: "deferred".to_string(),
            tool_call_id: "call-primary".to_string(),
            context_messages: Vec::new(),
            deferred_tool_calls: Vec::new(),
            user_timezone: None,
            permitted_tools: vec!["alpha".to_string(), "beta".to_string()],
            auto_approved_tools: Vec::new(),
        }
    }

    fn env<'a>(pending: &'a PendingApproval) -> DeferredEnv<'a> {
        DeferredEnv {
            job_ctx: JobContext::with_user("user-1", "web", "test"),
            env: MsgEnv {
                channel: "web".to_string(),
                user_id: "user-1".to_string(),
                metadata: serde_json::json!({}),
                timezone: None,
                content: String::new(),
            },
            pending,
        }
    }

    #[tokio::test]
    async fn each_deferred_exec_code_call_issues_its_own_authority() {
        let agent = make_agent().await;
        let pending = pending();
        let exec = env(&pending);

        let first = agent
            .deferred_job_context(
                &exec,
                "exec_code",
                &serde_json::json!({"allowed_tools": ["alpha"]}),
            )
            .await
            .expect("first authority");
        let second = agent
            .deferred_job_context(
                &exec,
                "exec_code",
                &serde_json::json!({"allowed_tools": ["beta"]}),
            )
            .await
            .expect("second authority");

        let first = first.broker.expect("first broker");
        let second = second.broker.expect("second broker");
        assert_eq!(first.table().len(), 1);
        assert_eq!(second.table().len(), 1);
        assert!(first.table().index_of("alpha").is_some());
        assert!(first.table().index_of("beta").is_none());
        assert!(second.table().index_of("beta").is_some());
        assert!(second.table().index_of("alpha").is_none());
    }

    #[tokio::test]
    async fn a_deferred_ordinary_tool_runs_without_a_broker() {
        let agent = make_agent().await;
        let pending = pending();
        let exec = env(&pending);

        let ctx = agent
            .deferred_job_context(&exec, "deferred_tool", &serde_json::json!({}))
            .await
            .expect("ordinary context");

        assert!(ctx.broker.is_none(), "ordinary tools issue no authority");
    }

    #[tokio::test]
    async fn a_deferred_exec_code_outside_the_ceiling_is_refused() {
        let agent = make_agent().await;
        let mut pending = pending();
        pending.permitted_tools = vec!["alpha".to_string()];
        let exec = env(&pending);

        let refused = agent
            .deferred_job_context(
                &exec,
                "exec_code",
                &serde_json::json!({"allowed_tools": ["beta"]}),
            )
            .await;

        assert!(
            refused.is_err(),
            "a name outside the caller's ceiling must not be issued"
        );
    }

    fn exec_code_call(id: &str, tool: &str) -> crate::llm::ToolCall {
        crate::llm::ToolCall {
            id: id.to_string(),
            name: "exec_code".to_string(),
            arguments: serde_json::json!({"allowed_tools": [tool]}),
        }
    }

    #[tokio::test]
    async fn a_deferred_exec_code_reaches_its_tool_with_a_broker() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let agent = make_agent_with(Some(Arc::new(BrokerProbe {
            seen: Arc::clone(&seen),
        })))
        .await;
        let pending = pending();
        let exec = env(&pending);

        let results = agent
            .execute_runnable_deferred(&[exec_code_call("call-1", "alpha")], &exec)
            .await;

        assert_eq!(results.len(), 1);
        assert!(
            results[0].1.is_ok(),
            "deferred exec_code should run: {:?}",
            results[0].1
        );
        assert_eq!(
            *seen.lock().expect("probe lock"),
            vec![true],
            "the deferred call must receive a broker"
        );
    }

    #[tokio::test]
    async fn a_parallel_deferred_batch_issues_authority_per_call() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let agent = make_agent_with(Some(Arc::new(BrokerProbe {
            seen: Arc::clone(&seen),
        })))
        .await;
        let pending = pending();
        let exec = env(&pending);

        let results = agent
            .execute_runnable_deferred(
                &[
                    exec_code_call("call-1", "alpha"),
                    exec_code_call("call-2", "beta"),
                ],
                &exec,
            )
            .await;

        assert_eq!(results.len(), 2);
        assert!(
            results.iter().all(|(_, result)| result.is_ok()),
            "every deferred call should run: {results:?}"
        );
        let seen = seen.lock().expect("probe lock");
        assert_eq!(seen.len(), 2, "both calls reached the tool");
        assert!(
            seen.iter().all(|carried| *carried),
            "each parallel call needs its own broker, got {seen:?}"
        );
    }
}
