//! Issuing `exec_code` authority after an approval.
//!
//! A pending request carries the caller's attenuated ceiling and auto-approval
//! snapshot, so an approved call rebuilds the same authority the dispatcher
//! would have issued before the pause. Outer approval never authorizes a
//! nested tool: the broker still re-checks every callback.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use uuid::Uuid;

use crate::agent::Agent;
use crate::agent::session::PendingApproval;
use crate::error::Error;
use crate::safety::SafetyLayer;
use crate::tools::monty::broker::{
    BrokerContext, BrokerServices, CallerPolicy, advertised_entries,
};
use crate::tools::{Tool, ToolRegistry};

type Advertised = HashMap<String, Arc<dyn Tool>>;

/// Implementations advertised when each pending approval was requested.
///
/// A `PendingApproval` is serialisable, so it can carry names but not tool
/// objects. The identities live here for the life of the process. A session
/// resumed in a new process has no entry, and its `exec_code` continuation is
/// refused rather than run against whatever the registry now holds.
fn advertised_store() -> &'static Mutex<HashMap<Uuid, Advertised>> {
    static STORE: OnceLock<Mutex<HashMap<Uuid, Advertised>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Record the implementations advertised for a new approval request.
pub(crate) fn remember_advertised(request_id: Uuid, advertised: Advertised) {
    advertised_store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(request_id, advertised);
}

/// Carry a request's snapshot to the request that supersedes it.
pub(crate) fn copy_advertised(from: Uuid, to: Uuid) {
    let mut store = advertised_store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(snapshot) = store.get(&from).cloned() {
        store.insert(to, snapshot);
    }
}

/// Drop a request's snapshot once it can no longer execute.
pub(crate) fn forget_advertised(request_id: Uuid) {
    advertised_store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&request_id);
}

/// The snapshot recorded for a request, if this process still holds it.
///
/// A pending approval authorises several calls (the primary `exec_code` and
/// any deferred ones), so the snapshot is cloned rather than taken.
fn advertised_for(request_id: Uuid) -> Option<Advertised> {
    advertised_store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&request_id)
        .cloned()
}

/// Drops a request's snapshot when the approval continuation ends.
///
/// The continuation is the only code that reads the snapshot, so its scope is
/// the snapshot's lifetime; a `Drop` guard covers every early return.
pub(super) struct ForgetOnDrop(Uuid);

impl Drop for ForgetOnDrop {
    fn drop(&mut self) {
        forget_advertised(self.0);
    }
}

/// Forget `request_id`'s snapshot when the returned guard is dropped.
pub(super) fn forget_on_drop(request_id: Uuid) -> ForgetOnDrop {
    ForgetOnDrop(request_id)
}

/// Rebuild the authority one approved `exec_code` call runs with.
///
/// `parameters` are the arguments of the call being executed, which may be the
/// pending call itself or a deferred call that follows it: each call exposes
/// the tools it asked for, under the ceiling the caller snapshot recorded.
///
/// # Errors
///
/// Returns an invalid-parameter error when the request names a tool outside
/// the caller's ceiling, one the registry no longer resolves, one whose
/// implementation was replaced after advertisement, or when the advertised
/// snapshot is no longer available.
pub(super) async fn approved_broker(
    agent: &Agent,
    user_id: &str,
    pending: &PendingApproval,
    parameters: &serde_json::Value,
) -> Result<BrokerContext, Error> {
    let advertised = advertised_for(pending.request_id).ok_or_else(|| {
        Error::from(crate::error::ToolError::InvalidParameters {
            name: "exec_code".to_string(),
            reason: "the approval's advertised tool snapshot is no longer \
                     available; re-run the request"
                .to_string(),
        })
    })?;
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
    let entries = advertised_entries(&services.tools, &advertised, &requested)
        .await
        .map_err(invalid_parameters)?;
    BrokerContext::from_entries(services, entries).map_err(invalid_parameters)
}

/// Report a refused authority build as an invalid `exec_code` request.
fn invalid_parameters(error: crate::tools::monty::capabilities::SelectionError) -> Error {
    crate::error::ToolError::InvalidParameters {
        name: "exec_code".to_string(),
        reason: error.to_string(),
    }
    .into()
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
