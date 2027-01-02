//! Unit tests for delegated tool execution within the dispatcher.

use std::sync::Arc;
use std::time::Duration;

use rstest::rstest;
use tokio::sync::Mutex;
use uuid::Uuid;

use super::*;
use crate::agent::agent_loop::{Agent, AgentDeps};
use crate::agent::cost_guard::{CostGuard, CostGuardConfig};
use crate::agent::session::Session;
use crate::channels::{ChannelManager, IncomingMessage};
use crate::config::{AgentConfig, SafetyConfig, SkillsConfig};
use crate::context::{ContextManager, JobContext};
use crate::hooks::{
    HookContext, HookEvent, HookFailureMode, HookOutcome, HookPoint, HookRegistry, NativeHook,
};
use crate::llm::LlmProvider;
use crate::safety::SafetyLayer;
use crate::testing::StubLlm;
use crate::tools::{ApprovalRequirement, Tool, ToolError, ToolFuture, ToolOutput, ToolRegistry};

struct MutateToolCallHook;

impl NativeHook for MutateToolCallHook {
    fn name(&self) -> &str {
        "mutate-tool-call"
    }

    fn hook_points(&self) -> &[HookPoint] {
        &[HookPoint::BeforeToolCall]
    }

    fn failure_mode(&self) -> HookFailureMode {
        HookFailureMode::FailClosed
    }

    async fn execute<'a>(
        &'a self,
        event: &'a HookEvent,
        _ctx: &'a HookContext,
    ) -> Result<HookOutcome, crate::hooks::HookError> {
        match event {
            HookEvent::ToolCall { parameters, .. } => {
                let mut modified = parameters.clone();
                modified["value"] = serde_json::json!("mutated");
                Ok(HookOutcome::modify(modified.to_string()))
            }
            _ => Ok(HookOutcome::ok()),
        }
    }
}

struct ApprovalTool;

impl Tool for ApprovalTool {
    fn name(&self) -> &str {
        "approval_tool"
    }

    fn description(&self) -> &str {
        "Approval-gated test tool"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": { "value": { "type": "string" } },
            "required": ["value"]
        })
    }

    fn execute<'a>(
        &'a self,
        _params: serde_json::Value,
        _ctx: &'a JobContext,
    ) -> ToolFuture<'a, Result<ToolOutput, ToolError>> {
        Box::pin(async move { Ok(ToolOutput::text("ok", Duration::from_secs(0))) })
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Always
    }
}

/// A stand-in for the `exec_code` tool so the call itself is advertised.
async fn make_test_agent() -> Agent {
    let hooks = Arc::new(HookRegistry::new());
    hooks.register(Arc::new(MutateToolCallHook)).await;

    let tools = Arc::new(ToolRegistry::new());
    let registered = tools.register(Arc::new(ApprovalTool)).await;
    assert!(registered, "test tool registration should succeed");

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
        skill_registry: None::<Arc<std::sync::RwLock<crate::skills::SkillRegistry>>>,
        skill_catalog: None,
        skills_config: SkillsConfig::default(),
        hooks,
        cost_guard: Arc::new(CostGuard::new(CostGuardConfig::default())),
        sse_tx: None,
        http_interceptor: None,
        transcription: None,
        document_extraction: None,
    };

    Agent::new(
        AgentConfig {
            name: "test-agent".to_string(),
            max_parallel_jobs: 1,
            job_timeout: Duration::from_secs(60),
            stuck_threshold: Duration::from_secs(60),
            repair_check_interval: Duration::from_secs(30),
            max_repair_attempts: 1,
            use_planning: false,
            session_idle_timeout: Duration::from_secs(300),
            allow_local_tools: false,
            max_cost_per_day_cents: None,
            max_actions_per_hour: None,
            max_tool_iterations: 5,
            auto_approve_tools: false,
            default_timezone: "UTC".to_string(),
            max_tokens_per_job: 0,
        },
        deps,
        Arc::new(ChannelManager::new()),
        None,
        None,
        None,
        Some(Arc::new(ContextManager::new(1))),
        None,
    )
}

fn make_delegate<'a>(
    agent: &'a Agent,
    session: Arc<Mutex<Session>>,
    thread_id: Uuid,
    message: &'a IncomingMessage,
) -> ChatDelegate<'a> {
    ChatDelegate {
        agent,
        session,
        thread_id,
        message,
        job_ctx: JobContext::with_user(&message.user_id, &message.channel, "test session"),
        advertised_tools: std::sync::Mutex::new(std::collections::HashMap::new()),
        active_skills: vec![],
        cached_prompt: String::new(),
        cached_prompt_no_tools: String::new(),
        nudge_at: 0,
        force_text_at: 0,
        user_tz: chrono_tz::UTC,
    }
}

/// Advertise every registered tool, as `before_llm_call` would.
///
/// `execute_tool_calls` admits only names in this snapshot, so a direct test
/// must populate it explicitly.
async fn advertise_all(agent: &Agent, delegate: &ChatDelegate<'_>) {
    let mut advertised = std::collections::HashMap::new();
    for definition in agent.tools().tool_definitions().await {
        if let Some(tool) = agent.tools().get(&definition.name).await {
            advertised.insert(definition.name.clone(), tool);
        }
    }
    *delegate
        .advertised_tools
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = advertised;
}

mod batch_split;
mod pinning;
mod snapshot;

#[rstest]
#[tokio::test]
async fn execute_tool_calls_records_hook_mutated_arguments_in_reasoning_context() {
    let agent = make_test_agent().await;
    let message = IncomingMessage::new("web", "user-1", "run tool");
    let mut session = Session::new("user-1");
    let thread_id = {
        let thread = session.create_thread();
        thread.start_turn("run tool");
        thread.id
    };
    let session = Arc::new(Mutex::new(session));
    let delegate = make_delegate(&agent, session, thread_id, &message);
    advertise_all(&agent, &delegate).await;
    let tool_call = crate::llm::ToolCall {
        id: "call-1".to_string(),
        name: "approval_tool".to_string(),
        arguments: serde_json::json!({ "value": "original" }),
    };
    let mut reason_ctx = ReasoningContext {
        available_tools: agent.tools().tool_definitions().await,
        ..ReasoningContext::default()
    };

    let outcome = execute_tool_calls(
        &delegate,
        vec![tool_call],
        Some("thinking".to_string()),
        &mut reason_ctx,
    )
    .await
    .expect("tool execution should succeed");

    assert!(
        matches!(
            outcome,
            Some(crate::agent::agentic_loop::LoopOutcome::NeedApproval(_))
        ),
        "approval-gated test tool should stop at NeedApproval"
    );

    let last_message = reason_ctx
        .messages
        .last()
        .expect("assistant tool-call message should be recorded");
    let recorded_calls = last_message
        .tool_calls
        .as_ref()
        .expect("assistant message should include tool calls");
    assert_eq!(recorded_calls.len(), 1, "expected one recorded tool call");
    assert_eq!(
        recorded_calls[0].arguments["value"],
        serde_json::json!("mutated"),
        "reasoning context should record hook-mutated arguments"
    );
}
