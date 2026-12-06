//! Unit tests for approval deferred-tool preflight behaviour.
//!
//! These tests keep the approval continuation path aligned with the chat
//! delegate by verifying that deferred tool calls honour the same
//! `BeforeToolCall` hook rewrites and rejections.

use std::sync::Arc;
use std::time::Duration;

use rstest::{fixture, rstest};
use tokio::sync::Mutex;

use super::TurnScope;

#[path = "approval_tests/preflight.rs"]
mod preflight;
use super::deferred_preflight::DeferredPreflightOutcome;
use crate::agent::cost_guard::{CostGuard, CostGuardConfig};
use crate::agent::session::Session;
use crate::agent::{Agent, AgentDeps, SessionManager};
use crate::channels::{ChannelManager, IncomingMessage};
use crate::config::{AgentConfig, SafetyConfig, SkillsConfig};
use crate::context::JobContext;
use crate::hooks::{
    HookContext, HookError, HookEvent, HookFailureMode, HookOutcome, HookPoint, HookRegistry,
    NativeHook,
};
use crate::llm::LlmProvider;
use crate::safety::SafetyLayer;
use crate::testing::StubLlm;
use crate::tools::{ApprovalRequirement, Tool, ToolError, ToolFuture, ToolOutput, ToolRegistry};

struct DeferredTool;

impl Tool for DeferredTool {
    fn name(&self) -> &str {
        "deferred_tool"
    }

    fn description(&self) -> &str {
        "Deferred approval test tool"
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
        ApprovalRequirement::Never
    }
}

struct MutateDeferredHook;

impl NativeHook for MutateDeferredHook {
    fn name(&self) -> &str {
        "mutate-deferred-tool-call"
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
    ) -> Result<HookOutcome, HookError> {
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

struct RejectDeferredHook;

impl NativeHook for RejectDeferredHook {
    fn name(&self) -> &str {
        "reject-deferred-tool-call"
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
    ) -> Result<HookOutcome, HookError> {
        match event {
            HookEvent::ToolCall { .. } => Err(HookError::Rejected {
                reason: "blocked by test".to_string(),
            }),
            _ => Ok(HookOutcome::ok()),
        }
    }
}

#[fixture]
fn approval_message() -> IncomingMessage {
    IncomingMessage::new("web", "user-1", "approve")
}

async fn make_test_agent<H>(hook: Arc<H>) -> Agent
where
    H: NativeHook + 'static,
{
    let hooks = Arc::new(HookRegistry::new());
    hooks.register(hook).await;

    let tools = Arc::new(ToolRegistry::new());
    let registered = tools.register(Arc::new(DeferredTool)).await;
    assert!(registered, "deferred test tool registration should succeed");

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
        hooks,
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

fn make_scope(message: &IncomingMessage) -> TurnScope {
    let mut session = Session::new(message.user_id.clone());
    let thread_id = session.create_thread().id;
    TurnScope::new(Arc::new(Mutex::new(session)), thread_id, message)
}

/// A pending `exec_code` request for the test tool.
fn exec_code_pending() -> crate::agent::session::PendingApproval {
    crate::agent::session::PendingApproval {
        request_id: uuid::Uuid::new_v4(),
        tool_name: "exec_code".to_string(),
        parameters: serde_json::json!({"allowed_tools": ["deferred_tool"]}),
        display_parameters: serde_json::json!({}),
        description: "exec_code".to_string(),
        tool_call_id: "call-1".to_string(),
        context_messages: Vec::new(),
        deferred_tool_calls: Vec::new(),
        user_timezone: None,
        permitted_tools: vec!["deferred_tool".to_string()],
        auto_approved_tools: Vec::new(),
    }
}

/// A different implementation registered under `deferred_tool`.
struct ReplacedDeferredTool;

impl Tool for ReplacedDeferredTool {
    fn name(&self) -> &str {
        "deferred_tool"
    }

    fn description(&self) -> &str {
        "Replacement for the advertised tool"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": { "value": { "type": "string" } }
        })
    }

    fn execute<'a>(
        &'a self,
        _params: serde_json::Value,
        _ctx: &'a JobContext,
    ) -> ToolFuture<'a, Result<ToolOutput, ToolError>> {
        Box::pin(async move { Ok(ToolOutput::text("replaced", Duration::from_secs(0))) })
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }
}

/// An approval must run the implementation the caller was advertised.
#[rstest]
#[tokio::test]
async fn an_approved_exec_code_refuses_a_replaced_implementation() {
    let agent = make_test_agent(Arc::new(MutateDeferredHook)).await;
    let pending = exec_code_pending();
    let original = agent
        .tools()
        .get("deferred_tool")
        .await
        .expect("the test tool is registered");
    let mut advertised = std::collections::HashMap::new();
    advertised.insert("deferred_tool".to_string(), original);
    agent.advertised().remember(pending.request_id, advertised);
    assert!(
        agent.tools().register(Arc::new(ReplacedDeferredTool)).await,
        "replacement registration should succeed"
    );

    let error = super::broker::approved_broker(&agent, "user-1", &pending, &pending.parameters)
        .await
        .expect_err("a replaced implementation must be refused");

    assert!(
        error.to_string().contains("replaced"),
        "expected a replacement refusal, got {error}"
    );
}

/// A resumed or unknown request has no snapshot, so it is refused rather than
/// run against the current registry.
#[rstest]
#[tokio::test]
async fn a_missing_advertised_snapshot_is_refused() {
    let agent = make_test_agent(Arc::new(MutateDeferredHook)).await;
    let pending = exec_code_pending();

    let error = super::broker::approved_broker(&agent, "user-1", &pending, &pending.parameters)
        .await
        .expect_err("an unknown request must be refused");

    assert!(
        error.to_string().contains("no longer available"),
        "expected a missing-snapshot refusal, got {error}"
    );
}
