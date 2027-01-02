//! Deferred authority issuance.
//!
//! Each deferred `exec_code` call issues authority for itself, under the
//! ceiling the pending approval recorded. Two calls in one batch must not
//! see each other's table, and an ordinary deferred tool carries no broker.

use std::sync::Arc;

use pretty_assertions::assert_eq;
use uuid::Uuid;

use super::*;

#[path = "tests/restage.rs"]
mod restage;
use crate::agent::cost_guard::{CostGuard, CostGuardConfig};
use crate::agent::{AgentDeps, SessionManager};
use crate::channels::ChannelManager;
use crate::config::{AgentConfig, SafetyConfig, SkillsConfig};
use crate::hooks::HookRegistry;
use crate::llm::LlmProvider;
use crate::safety::SafetyLayer;
use crate::testing::StubLlm;
use crate::tools::{ApprovalRequirement, Tool, ToolError, ToolFuture, ToolOutput, ToolRegistry};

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
                .push(ctx.monty_broker().is_some());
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

/// Record the implementations advertised for `pending`, as the dispatcher
/// does when it creates the approval request.
async fn advertise(agent: &Agent, pending: &PendingApproval, names: &[&str]) {
    let mut advertised = std::collections::HashMap::new();
    for name in names {
        if let Some(tool) = agent.tools().get(name).await {
            advertised.insert((*name).to_string(), tool);
        }
    }
    agent.advertised().remember(pending.request_id, advertised);
}

#[tokio::test]
async fn each_deferred_exec_code_call_issues_its_own_authority() {
    let agent = make_agent().await;
    let pending = pending();
    let exec = env(&pending);
    advertise(&agent, &pending, &["alpha", "beta", "exec_code"]).await;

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

    let first = first.monty_broker().expect("first broker");
    let second = second.monty_broker().expect("second broker");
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
    advertise(&agent, &pending, &["alpha", "beta", "exec_code"]).await;

    let ctx = agent
        .deferred_job_context(&exec, "deferred_tool", &serde_json::json!({}))
        .await
        .expect("ordinary context");

    assert!(
        ctx.monty_broker().is_none(),
        "ordinary tools issue no authority"
    );
}

#[tokio::test]
async fn a_deferred_exec_code_outside_the_ceiling_is_refused() {
    let agent = make_agent().await;
    let mut pending = pending();
    pending.permitted_tools = vec!["alpha".to_string()];
    let exec = env(&pending);
    advertise(&agent, &pending, &["alpha", "beta", "exec_code"]).await;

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
    advertise(&agent, &pending, &["alpha", "beta", "exec_code"]).await;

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
    advertise(&agent, &pending, &["alpha", "beta", "exec_code"]).await;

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

/// Authority is issued per call; an ordinary tool must not inherit it.
#[tokio::test]
async fn an_ordinary_deferred_tool_does_not_inherit_the_primary_broker() {
    let agent = make_agent().await;
    let pending = pending();
    let first = env(&pending);
    advertise(&agent, &pending, &["alpha", "beta", "exec_code"]).await;
    let primary = agent
        .deferred_job_context(
            &first,
            "exec_code",
            &serde_json::json!({"allowed_tools": ["alpha"]}),
        )
        .await
        .expect("primary authority");
    assert!(
        primary.monty_broker().is_some(),
        "the primary exec_code call carries a broker"
    );

    let second = DeferredEnv {
        job_ctx: primary,
        ..first
    };
    let ordinary = agent
        .deferred_job_context(&second, "deferred_tool", &serde_json::json!({}))
        .await
        .expect("ordinary context");
    assert!(
        ordinary.monty_broker().is_none(),
        "an ordinary tool must not inherit the primary call's authority"
    );
}
