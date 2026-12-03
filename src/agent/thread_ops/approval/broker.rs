//! Issuing `exec_code` authority after an approval.
//!
//! A pending request carries the caller's attenuated ceiling and auto-approval
//! snapshot, so an approved call rebuilds the same authority the dispatcher
//! would have issued before the pause. Outer approval never authorizes a
//! nested tool: the broker still re-checks every callback.

use std::sync::Arc;

use crate::agent::Agent;
use crate::agent::session::PendingApproval;
use crate::error::Error;
use crate::safety::SafetyLayer;
use crate::tools::ToolRegistry;
use crate::tools::monty::broker::{BrokerContext, BrokerServices, CallerPolicy};

/// Rebuild the authority one approved `exec_code` call runs with.
///
/// `parameters` are the arguments of the call being executed, which may be the
/// pending call itself or a deferred call that follows it: each call exposes
/// the tools it asked for, under the ceiling the caller snapshot recorded.
///
/// # Errors
///
/// Returns an invalid-parameter error when the request names a tool outside
/// the caller's ceiling, or one the registry no longer resolves.
pub(super) async fn approved_broker(
    agent: &Agent,
    user_id: &str,
    pending: &PendingApproval,
    parameters: &serde_json::Value,
) -> Result<BrokerContext, Error> {
    let requested = requested_tools(parameters);
    let policy = CallerPolicy {
        user_id: user_id.to_string(),
        hook_context: "chat".to_string(),
        auto_approved: pending.auto_approved_tools.iter().cloned().collect(),
        permitted: Some(pending.permitted_tools.iter().cloned().collect()),
    };
    let services = BrokerServices {
        tools: Arc::clone(agent.tools()) as Arc<ToolRegistry>,
        safety: Arc::clone(agent.safety()) as Arc<SafetyLayer>,
        hooks: Some(Arc::clone(agent.hooks())),
        policy,
    };
    BrokerContext::new(services, &requested)
        .await
        .map_err(|error| {
            crate::error::ToolError::InvalidParameters {
                name: "exec_code".to_string(),
                reason: error.to_string(),
            }
            .into()
        })
}

/// Read the tool names an `exec_code` call asked to expose.
fn requested_tools(parameters: &serde_json::Value) -> Vec<String> {
    parameters
        .get("allowed_tools")
        .and_then(serde_json::Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}
