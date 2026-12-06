//! Issuing `exec_code` authority after an approval.
//!
//! A pending request carries the caller's attenuated ceiling and auto-approval
//! snapshot, so an approved call rebuilds the same authority the dispatcher
//! would have issued before the pause. Outer approval never authorizes a
//! nested tool: the broker still re-checks every callback.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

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
/// A `PendingApproval` is serializable, so it can carry names but not tool
/// objects. The agent owns this store: entries live for this process only, and
/// a session resumed in a new process has none, so its `exec_code`
/// continuation is refused rather than run against whatever the registry now
/// holds.
#[derive(Clone, Default)]
pub(crate) struct AdvertisedStore {
    entries: Arc<Mutex<HashMap<Uuid, Advertised>>>,
}

impl AdvertisedStore {
    /// Record the implementations advertised for a new approval request.
    pub(crate) fn remember(&self, request_id: Uuid, advertised: Advertised) {
        self.lock().insert(request_id, advertised);
    }

    /// Carry a request's snapshot to the request that supersedes it.
    pub(crate) fn copy(&self, from: Uuid, to: Uuid) {
        let mut entries = self.lock();
        if let Some(snapshot) = entries.get(&from).cloned() {
            entries.insert(to, snapshot);
        }
    }

    /// Drop a request's snapshot once it can no longer execute.
    pub(crate) fn forget(&self, request_id: Uuid) {
        self.lock().remove(&request_id);
    }

    /// One advertised implementation recorded for a request.
    pub(crate) fn tool_for(&self, request_id: Uuid, name: &str) -> Option<Arc<dyn Tool>> {
        self.get(request_id)?.get(name).cloned()
    }

    /// The snapshot recorded for a request, if this process still holds it.
    ///
    /// A pending approval authorizes several calls (the primary `exec_code`
    /// and any deferred ones), so the snapshot is cloned rather than taken.
    fn get(&self, request_id: Uuid) -> Option<Advertised> {
        self.lock().get(&request_id).cloned()
    }

    /// Forget `request_id`'s snapshot when the returned guard is dropped.
    pub(super) fn forget_on_drop(&self, request_id: Uuid) -> ForgetOnDrop {
        ForgetOnDrop {
            store: self.clone(),
            request_id,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Advertised>> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Drops a request's snapshot when the approval continuation ends.
///
/// The continuation is the only code that reads the snapshot, so its scope is
/// the snapshot's lifetime; a `Drop` guard covers every early return.
pub(super) struct ForgetOnDrop {
    store: AdvertisedStore,
    request_id: Uuid,
}

impl Drop for ForgetOnDrop {
    fn drop(&mut self) {
        self.store.forget(self.request_id);
    }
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
    let advertised = agent.advertised().get(pending.request_id).ok_or_else(|| {
        Error::from(crate::error::ToolError::InvalidParameters {
            name: "exec_code".to_string(),
            reason: "the approval's advertised tool snapshot is no longer \
                     available; re-run the request"
                .to_string(),
        })
    })?;
    let requested =
        crate::tools::monty::allowed_tools(parameters.get("allowed_tools")).map_err(|reason| {
            crate::error::ToolError::InvalidParameters {
                name: "exec_code".to_string(),
                reason,
            }
        })?;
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

#[cfg(test)]
mod tests {
    //! The snapshot store's lifetime and guard behaviour.

    use super::*;

    fn snapshot() -> Advertised {
        HashMap::new()
    }

    #[test]
    fn a_guard_forgets_its_request_when_dropped() {
        let store = AdvertisedStore::default();
        let kept = Uuid::new_v4();
        let dropped = Uuid::new_v4();
        store.remember(kept, snapshot());
        store.remember(dropped, snapshot());

        {
            let _guard = store.forget_on_drop(dropped);
        }

        assert!(
            store.get(dropped).is_none(),
            "the guard forgets its request"
        );
        assert!(store.get(kept).is_some(), "other requests are untouched");
    }

    #[test]
    fn a_completed_continuation_removes_its_snapshot() {
        let store = AdvertisedStore::default();
        let request = Uuid::new_v4();
        store.remember(request, snapshot());

        store.forget(request);

        assert!(store.get(request).is_none());
    }

    #[test]
    fn a_restaged_request_inherits_the_snapshot() {
        let store = AdvertisedStore::default();
        let original = Uuid::new_v4();
        let restaged = Uuid::new_v4();
        store.remember(original, snapshot());

        store.copy(original, restaged);

        assert!(store.get(restaged).is_some());
    }
}
