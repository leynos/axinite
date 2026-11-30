//! The result of executing one setup submission.

use super::setup_apply::{FieldOutcome, FieldOutcomeReport};
use super::setup_schema::SetupSnapshot;

/// Result of executing one setup submission.
#[derive(Clone, Debug)]
pub struct SetupApplication {
    pub(super) outcomes: Vec<FieldOutcomeReport>,
    pub(super) snapshot: SetupSnapshot,
    /// Whether the post-write snapshot could be read.
    pub(super) readiness_known: bool,
    pub(super) activated: bool,
    pub(super) auth_url: Option<String>,
    pub(super) message: String,
    pub(super) credentials_changed: bool,
    /// Store error text when the read-back failed; safe to surface.
    pub(super) error: Option<String>,
}

impl SetupApplication {
    /// Per-field outcomes in execution order.
    pub fn outcomes(&self) -> &[FieldOutcomeReport] {
        &self.outcomes
    }

    /// Status recomputed from the stores after execution.
    pub fn snapshot(&self) -> &SetupSnapshot {
        &self.snapshot
    }

    /// Whether the extension was activated.
    pub fn activated(&self) -> bool {
        self.activated
    }

    /// Whether the post-write state could be read back.
    pub fn readiness_known(&self) -> bool {
        self.readiness_known
    }

    /// The read-back failure, when there was one.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the submission completed without an ambiguous outcome.
    pub fn succeeded(&self) -> bool {
        self.readiness_known
            && self.error.is_none()
            && !self
                .outcomes
                .iter()
                .any(|report| report.outcome().is_ambiguous())
    }

    /// OAuth URL to complete, when activation started one.
    pub fn auth_url(&self) -> Option<&str> {
        self.auth_url.as_deref()
    }

    /// Human-readable, value-free result message.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The stable, value-free category for a submission that did not fully
    /// succeed, or `None` when it did.
    pub fn category(&self) -> Option<&'static str> {
        if self.succeeded() {
            return None;
        }
        if !self.readiness_known {
            return Some("state_unknown");
        }
        if self
            .outcomes
            .iter()
            .any(|report| report.outcome() == FieldOutcome::Indeterminate)
        {
            return Some("write_indeterminate");
        }
        if self.error.is_some() {
            return Some("grant_cleanup_failed");
        }
        None
    }

    /// Whether the submission wrote at least one credential.
    ///
    /// Activation purges a tool's OAuth grant only when this is true, so an
    /// endpoint-only edit keeps the existing token.
    pub fn credentials_changed(&self) -> bool {
        self.credentials_changed
    }
}
