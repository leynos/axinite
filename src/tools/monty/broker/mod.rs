//! Parent-side mediation of guest tool callbacks.
//!
//! A [`BrokerContext`] is the immutable authority a caller issues for one
//! `exec_code` invocation: the selected tools, their pinned identities, the
//! caller's current auto-approval snapshot, and the safety and hook services
//! the callback must pass through. A callback refused before dispatch returns
//! a typed [`BrokerDenial`] and performs no side effect. Two failures can only
//! be detected after dispatch — a result over the frame limit, or arguments
//! the tool's own contract rejects at execution time — and those leave
//! whatever effect the tool already performed.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use monty_protocol::{DenialCode, MAX_FRAME_BYTES, validate_arguments};
use serde_json::Value;

use crate::context::JobContext;
use crate::hooks::{HookEvent, HookOutcome};
use crate::safety::SafetyLayer;
use crate::tools::monty::capabilities::{SelectedTools, SelectionError, ToolEntry};
use crate::tools::{
    ApprovalRequirement, Tool, ToolRegistry, execute::execute_resolved_tool_with_safety,
    redact_params,
};
use monty_capabilities::MAX_SELECTED_TOOLS;

mod advertised;
mod mediate;

pub use advertised::advertised_entries;

/// The largest tool result the broker will hand to the helper.
///
/// The frame ceiling covers the whole envelope, so a result that alone filled
/// it could not be encoded with its run id, call id and framing.
pub const MAX_BROKER_RESULT_BYTES: usize = MAX_FRAME_BYTES - 16 * 1024;

/// The caller's current policy snapshot for nested callbacks.
#[derive(Clone, Debug, Default)]
pub struct CallerPolicy {
    /// The user the caller acts for.
    pub user_id: String,
    /// The caller's hook context label.
    pub hook_context: String,
    /// Tools the caller's session has already auto-approved.
    pub auto_approved: HashSet<String>,
    /// The authority ceiling the caller advertises: the names its own skill
    /// attenuation left visible.
    ///
    /// `None` means the caller supplied no snapshot at all — a legacy pending
    /// request, say — so the registry, hook and approval checks are the only
    /// ceiling. `Some` is always authoritative, including when it is empty: a
    /// caller whose attenuation left nothing visible must not be able to name
    /// a registered tool. An empty set and "no ceiling" are therefore
    /// different values, and collapsing them would let a caller with no
    /// visible tools select any registered one.
    pub permitted: Option<HashSet<String>>,
}

impl CallerPolicy {
    /// Report whether the caller's own ceiling admits `name`.
    pub fn permits(&self, name: &str) -> bool {
        self.permitted
            .as_ref()
            .is_none_or(|permitted| permitted.contains(name))
    }
}

/// The immutable services one `exec_code` invocation's broker needs.
///
/// Grouping them keeps every `BrokerContext` method to the callback it
/// mediates, rather than repeating the registry, safety layer and hooks.
#[derive(Clone)]
pub struct BrokerServices {
    /// The registry callbacks resolve against.
    pub tools: Arc<ToolRegistry>,
    /// The layer every parameter and result passes through.
    pub safety: Arc<SafetyLayer>,
    /// The caller's hook registry, when the caller has one.
    pub hooks: Option<Arc<crate::hooks::HookRegistry>>,
    /// The caller's policy snapshot.
    pub policy: CallerPolicy,
}

/// One callback being mediated: its name, index in the table, arguments and
/// the job it runs for.
struct Callback<'a> {
    name: &'a str,
    index: usize,
    arguments: &'a Value,
    job_ctx: &'a JobContext,
}

/// A typed refusal to service a callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokerDenial {
    /// The wire failure class.
    pub code: DenialCode,
    /// A redacted, bounded operator-facing message.
    pub message: String,
    /// Whether the tool had already run when the denial was detected.
    ///
    /// A post-dispatch denial is not a safe retry signal: the callback's
    /// effect may already have happened.
    pub after_dispatch: bool,
}

impl BrokerDenial {
    /// Creates a denial with the given wire code.
    pub fn new(code: DenialCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            after_dispatch: false,
        }
    }

    /// Mark a denial detected after the tool ran.
    pub fn after_dispatch(mut self) -> Self {
        self.after_dispatch = true;
        self
    }

    /// The denial produced when a caller supplies no broker capability.
    pub fn unavailable() -> Self {
        Self::new(
            DenialCode::BrokerUnavailable,
            "exec_code requires a caller-issued broker",
        )
    }
}

impl std::fmt::Display for BrokerDenial {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:?}: {}", self.code, self.message)
    }
}

/// One callback the broker is asked to mediate.
#[derive(Debug, Clone, Copy)]
pub struct CallRequest<'a> {
    /// The tool the guest asked for.
    pub name: &'a str,
    /// The arguments the guest sent.
    pub arguments: &'a Value,
}

/// The authority carried by a caller into one `exec_code` invocation.
pub struct BrokerContext {
    table: SelectedTools,
    services: BrokerServices,
    /// Callbacks mediated through this authority, for bounded diagnostic
    /// correlation. Logged with; never used as a metric label.
    calls: std::sync::atomic::AtomicUsize,
}

impl JobContext {
    /// The caller-issued broker for this invocation, when it has one.
    ///
    /// `exec_code` refuses to run without it: a context that never received
    /// authority fails closed rather than starting a guest that could not
    /// call back.
    pub fn monty_broker(&self) -> Option<Arc<BrokerContext>> {
        self.authority.downcast::<BrokerContext>()
    }

    /// Attach caller-issued authority for one invocation.
    pub fn set_monty_broker(&mut self, broker: Arc<BrokerContext>) {
        self.authority = crate::context::ToolAuthority::new(broker);
    }

    /// Drop any authority inherited from a previous invocation.
    pub fn clear_monty_broker(&mut self) {
        self.authority = crate::context::ToolAuthority::default();
    }
}

impl std::fmt::Debug for BrokerContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BrokerContext")
            .field("table", &self.table)
            .field("user_id", &self.services.policy.user_id)
            .field("hooks", &self.services.hooks.is_some())
            .finish_non_exhaustive()
    }
}

impl BrokerContext {
    /// Builds the authority for one run.
    ///
    /// The requested names are checked against the caller's own ceiling before
    /// the registry is consulted, so a run cannot name a tool the caller's
    /// skill attenuation removed.
    ///
    /// # Parameters
    ///
    /// - `services`: the registry, safety layer, hooks and caller policy.
    /// - `requested`: the tool names to resolve from the live registry.
    ///
    /// # Returns
    ///
    /// The authority, with its immutable name-sorted table.
    ///
    /// # Errors
    ///
    /// Returns [`SelectionError`] when the requested names cannot be resolved
    /// into a valid immutable table, or when one lies outside the ceiling.
    pub async fn new(
        services: BrokerServices,
        requested: &[String],
    ) -> Result<Self, SelectionError> {
        if let Some(name) = requested.iter().find(|name| !services.policy.permits(name)) {
            return Err(SelectionError::OutsideCallerAuthority { name: name.clone() });
        }
        let table = SelectedTools::resolve(&services.tools, requested).await?;
        Ok(Self {
            table,
            services,
            calls: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    /// Builds the authority from implementations that were already resolved.
    ///
    /// # Parameters
    ///
    /// - `services`: the registry, safety layer, hooks and caller policy.
    /// - `entries`: the implementations to pin, already resolved by the
    ///   caller from what it advertised.
    ///
    /// # Returns
    ///
    /// The authority, with its immutable name-sorted table.
    ///
    /// # Errors
    ///
    /// Returns [`SelectionError`] when an entry lies outside the caller's
    /// ceiling or its schema is outside the guest's supported subset.
    pub fn from_entries(
        services: BrokerServices,
        entries: Vec<ToolEntry>,
    ) -> Result<Self, SelectionError> {
        if let Some(entry) = entries
            .iter()
            .find(|entry| !services.policy.permits(entry.name()))
        {
            return Err(SelectionError::OutsideCallerAuthority {
                name: entry.name().to_string(),
            });
        }
        let table = SelectedTools::from_entries(entries)?;
        Ok(Self {
            table,
            services,
            calls: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    /// The selected table, for the start message.
    pub fn table(&self) -> &SelectedTools {
        &self.table
    }
}

/// Parse a hook's rewritten arguments and put the redacted values back.
///
/// A hook sees `sensitive` fields as `[REDACTED]`, because it must not read a
/// secret it was not given. Dispatching its rewrite verbatim would therefore
/// replace the real value with the marker, so the original value is restored
/// for each sensitive key the caller supplied — the same contract the chat
/// preflight applies to hook rewrites.
fn restore_sensitive(
    rewritten: &str,
    original: &Value,
    sensitive: &[&str],
) -> Result<Value, BrokerDenial> {
    let mut parsed = serde_json::from_str::<Value>(rewritten).map_err(|_| {
        BrokerDenial::new(
            DenialCode::ContractError,
            "hook returned arguments that are not JSON",
        )
    })?;
    let Some(object) = parsed.as_object_mut() else {
        return Ok(parsed);
    };
    for key in sensitive {
        if let Some(value) = original.get(*key) {
            object.insert((*key).to_string(), value.clone());
        }
    }
    Ok(parsed)
}

fn approval_denial(
    tool: &dyn Tool,
    name: &str,
    arguments: &Value,
    policy: &CallerPolicy,
) -> Option<BrokerDenial> {
    match tool.requires_approval(arguments) {
        ApprovalRequirement::Never => None,
        ApprovalRequirement::Always => Some(BrokerDenial::new(
            DenialCode::ApprovalRequired,
            "this tool always requires interactive approval, which exec_code cannot mediate",
        )),
        ApprovalRequirement::UnlessAutoApproved => {
            if policy.auto_approved.contains(name) {
                None
            } else {
                Some(BrokerDenial::new(
                    DenialCode::ApprovalRequired,
                    "this tool requires interactive approval, which exec_code cannot mediate",
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "telemetry_tests.rs"]
mod telemetry_tests;

#[cfg(test)]
#[path = "approval_tests.rs"]
mod approval_tests;
