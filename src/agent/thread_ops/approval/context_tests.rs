//! Timezone selection for an approval continuation.

use std::sync::Arc;

use super::MsgEnv;
use crate::agent::Agent;
use crate::agent::cost_guard::{CostGuard, CostGuardConfig};
use crate::agent::{AgentDeps, SessionManager};
use crate::channels::ChannelManager;
use crate::config::{AgentConfig, SafetyConfig, SkillsConfig};
use crate::hooks::HookRegistry;
use crate::llm::LlmProvider;
use crate::safety::SafetyLayer;
use crate::testing::StubLlm;
use crate::tools::ToolRegistry;

async fn test_agent_with_channels(channels: Arc<ChannelManager>) -> Agent {
    Agent::new(
        AgentConfig::for_testing(),
        AgentDeps {
            store: None,
            llm: Arc::new(StubLlm::new("ok")) as Arc<dyn LlmProvider>,
            cheap_llm: None,
            safety: Arc::new(SafetyLayer::new(&SafetyConfig {
                max_output_length: 100_000,
                injection_check_enabled: false,
            })),
            tools: Arc::new(ToolRegistry::new()),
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
        },
        channels,
        None,
        None,
        None,
        None,
        Some(Arc::new(SessionManager::new())),
    )
}

async fn test_agent() -> Agent {
    test_agent_with_channels(Arc::new(ChannelManager::new())).await
}

fn timezone_env(timezone: Option<&str>) -> MsgEnv {
    MsgEnv {
        channel: "web".to_string(),
        user_id: "user-1".to_string(),
        metadata: serde_json::json!({}),
        timezone: timezone.map(str::to_string),
        content: String::new(),
    }
}

fn timezone_pending(timezone: Option<&str>) -> crate::agent::session::PendingApproval {
    crate::agent::session::PendingApproval {
        request_id: uuid::Uuid::new_v4(),
        tool_name: "deferred_tool".to_string(),
        parameters: serde_json::json!({}),
        display_parameters: serde_json::json!({}),
        description: "deferred_tool".to_string(),
        tool_call_id: "call-1".to_string(),
        context_messages: Vec::new(),
        deferred_tool_calls: Vec::new(),
        user_timezone: timezone.map(str::to_string),
        permitted_tools: Vec::new(),
        auto_approved_tools: Vec::new(),
    }
}

/// The message's valid timezone wins over the stored fallback.
#[tokio::test]
async fn a_valid_message_timezone_is_used() {
    let agent = test_agent().await;
    let job_ctx = agent
        .build_job_context_for_approval(
            &timezone_env(Some("Europe/Paris")),
            &timezone_pending(Some("UTC")),
        )
        .await
        .expect("context");
    assert_eq!(job_ctx.user_timezone, "Europe/Paris");
}

/// An invalid message timezone falls back to the stored value.
#[tokio::test]
async fn an_invalid_message_timezone_falls_back_to_the_stored_value() {
    let agent = test_agent().await;
    let job_ctx = agent
        .build_job_context_for_approval(
            &timezone_env(Some("Not/AZone")),
            &timezone_pending(Some("UTC")),
        )
        .await
        .expect("context");
    assert_eq!(job_ctx.user_timezone, "UTC");
}

/// With neither value set, the context keeps its default.
#[tokio::test]
async fn no_timezone_keeps_the_default() {
    let agent = test_agent().await;
    let job_ctx = agent
        .build_job_context_for_approval(&timezone_env(None), &timezone_pending(None))
        .await
        .expect("context");
    assert_eq!(job_ctx.user_timezone, "UTC");
}

/// A successful primary call emits a `ToolResult` preview.
#[tokio::test]
async fn a_successful_primary_call_emits_a_preview() {
    use crate::tools::{ApprovalRequirement, NativeTool, ToolError, ToolOutput};

    struct PreviewTool;

    impl NativeTool for PreviewTool {
        fn name(&self) -> &str {
            "preview_tool"
        }

        fn description(&self) -> &str {
            "preview test tool"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object", "properties": {}})
        }

        async fn execute(
            &self,
            _params: serde_json::Value,
            _ctx: &crate::context::JobContext,
        ) -> Result<ToolOutput, ToolError> {
            Ok(ToolOutput::success(
                serde_json::json!({"value": "visible"}),
                std::time::Duration::ZERO,
            ))
        }

        fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
            ApprovalRequirement::Never
        }
    }

    let (stub, _sender) = crate::testing::StubChannel::new("web");
    let statuses = stub.captured_statuses_handle();
    let channels = Arc::new(ChannelManager::new());
    channels.add(Box::new(stub)).await;
    let agent = test_agent_with_channels(channels).await;
    let tool: Arc<dyn crate::tools::Tool> = Arc::new(PreviewTool);
    agent.tools().register_sync(Arc::clone(&tool));

    let pending = timezone_pending(None);
    let mut advertised = std::collections::HashMap::new();
    advertised.insert("preview_tool".to_string(), tool);
    agent.advertised().remember(pending.request_id, advertised);
    let mut pending = pending;
    pending.tool_name = "preview_tool".to_string();
    let job_ctx = agent
        .build_job_context_for_approval(&timezone_env(None), &pending)
        .await
        .expect("context");

    let (result, _) = agent
        .execute_primary_tool_and_notify(&timezone_env(None), &pending, &job_ctx)
        .await;

    assert!(result.is_ok(), "{result:?}");
    assert!(
        statuses
            .lock()
            .expect("statuses")
            .iter()
            .any(|status| matches!(status, crate::channels::StatusUpdate::ToolResult { .. })),
        "a non-empty result emits a preview"
    );
}
