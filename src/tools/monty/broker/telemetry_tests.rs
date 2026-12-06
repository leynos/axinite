//! Log-safety tests for broker denials.

use std::sync::Arc;
use std::time::Duration;

use monty_protocol::DenialCode;
use serde_json::{Value, json};

use crate::context::JobContext;
use crate::safety::SafetyLayer;
use crate::tools::monty::broker::{BrokerContext, BrokerServices, CallerPolicy};
use crate::tools::{ApprovalRequirement, NativeTool, ToolError, ToolOutput, ToolRegistry};

struct SilentTool;

impl NativeTool for SilentTool {
    fn name(&self) -> &str {
        "alpha"
    }

    fn description(&self) -> &str {
        "silent stub"
    }

    fn parameters_schema(&self) -> Value {
        json!({"type": "object", "properties": {}, "additionalProperties": false})
    }

    async fn execute(&self, _params: Value, _ctx: &JobContext) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::success(json!(null), Duration::ZERO))
    }

    fn requires_approval(&self, _params: &Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }
}

async fn broker() -> Arc<BrokerContext> {
    let registry = ToolRegistry::new();
    registry.register_sync(Arc::new(SilentTool));
    let services = BrokerServices {
        tools: Arc::new(registry),
        safety: Arc::new(SafetyLayer::new(&crate::config::SafetyConfig {
            max_output_length: 100_000,
            injection_check_enabled: false,
        })),
        hooks: None,
        policy: CallerPolicy {
            user_id: "user".to_string(),
            hook_context: "chat".to_string(),
            auto_approved: Default::default(),
            permitted: Default::default(),
        },
    };
    Arc::new(
        BrokerContext::new(services, &["alpha".to_string()])
            .await
            .expect("broker"),
    )
}

/// The guest chooses the denied name, so only a selected name may be logged.
#[tokio::test]
#[tracing_test::traced_test]
async fn an_unselected_callback_name_never_reaches_the_log() {
    const SENTINEL: &str = "SENTINEL-TOKEN-7f3c9a1e";
    let broker = broker().await;

    let denial = broker
        .mediate(SENTINEL, &json!({}), &JobContext::default())
        .await
        .expect_err("an unselected name is refused");

    assert_eq!(denial.code, DenialCode::NotAllowed);
    assert!(
        !logs_contain(SENTINEL),
        "the guest-supplied name must not reach the log"
    );
    assert!(
        logs_contain("<unselected>"),
        "the placeholder should identify the denial"
    );
}
