//! Regression tests for outer approval and nested callbacks.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use monty_protocol::DenialCode;
use serde_json::{Value, json};

use crate::context::JobContext;
use crate::safety::SafetyLayer;
use crate::tools::monty::broker::{BrokerContext, BrokerServices, CallerPolicy};
use crate::tools::{ApprovalRequirement, NativeTool, ToolError, ToolOutput, ToolRegistry};

struct GuardedTool {
    calls: Arc<AtomicUsize>,
}

impl NativeTool for GuardedTool {
    fn name(&self) -> &str {
        "guarded"
    }

    fn description(&self) -> &str {
        "requires interactive approval unless pre-approved"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {"query": {"type": "string"}},
            "required": ["query"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, _params: Value, _ctx: &JobContext) -> Result<ToolOutput, ToolError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ToolOutput::success(
            json!({"ok": true}),
            Duration::from_millis(1),
        ))
    }

    fn requires_approval(&self, _params: &Value) -> ApprovalRequirement {
        ApprovalRequirement::UnlessAutoApproved
    }
}

async fn broker(calls: &Arc<AtomicUsize>) -> Arc<BrokerContext> {
    let registry = ToolRegistry::new();
    registry.register_sync(Arc::new(GuardedTool {
        calls: Arc::clone(calls),
    }));
    let mut auto_approved = std::collections::HashSet::new();
    auto_approved.insert("exec_code".to_string());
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
            auto_approved,
            permitted: Default::default(),
        },
    };
    Arc::new(
        BrokerContext::new(services, &["guarded".to_string()])
            .await
            .expect("broker"),
    )
}

/// An approved outer `exec_code` call does not authorize a nested callback.
///
/// The plan requires a negative control that treats outer approval as nested
/// approval to fail. Here the caller's session has auto-approved the outer
/// `exec_code` name; a nested tool that still needs interactive approval must
/// be denied with no effect. A mutation that let the outer name cover nested
/// calls (`policy.auto_approved.contains("exec_code")`) would run the tool and
/// fail this test.
#[tokio::test]
async fn outer_approval_does_not_authorize_a_nested_callback() {
    let calls = Arc::new(AtomicUsize::new(0));
    let broker = broker(&calls).await;

    let denial = broker
        .mediate("guarded", &json!({"query": "x"}), &JobContext::default())
        .await
        .expect_err("outer approval must not authorize the nested call");

    assert_eq!(denial.code, DenialCode::ApprovalRequired);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "the nested tool must not run"
    );
}
