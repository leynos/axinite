//! The result of executing one setup submission.
//!
//! [`SetupApplication`] is produced by
//! `setup_apply` and classifies the post-write
//! state as completed, partial, state-unknown, or grant-cleanup-failed.
//! [`SetupApplication::category`] applies a fixed priority: an unknown read-back
//! first, then an indeterminate write, a definite write failure, and finally a
//! grant-cleanup failure, so clients receive one stable category per
//! submission. [`CompletedOutcome`] keeps completed results value-free for the
//! transport to render.

use super::setup_apply::{FieldOutcome, FieldOutcomeReport};
use super::setup_schema::SetupSnapshot;

/// Value-free outcome kind for a submission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupOutcomeKind {
    /// The post-write state could not be read back.
    StateUnknown,
    /// At least one write outcome is ambiguous.
    Partial,
    /// The previous OAuth grant could not be cleared.
    GrantCleanupFailed {
        /// Safe error text from the cleanup.
        error: String,
    },
    /// The submission completed; the transport renders its message.
    Completed,
}

/// Value-free summary of a completed submission.
///
/// The manager records what happened; the transport renders the user-facing
/// sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompletedOutcome {
    /// Activation readiness could not be read.
    ReadinessUnknown {
        /// Safe error text from the readiness read.
        error: String,
    },
    /// Required declarations remain unsatisfied; the snapshot names them.
    Incomplete,
    /// The channel activated with its own detail message.
    ChannelActivated {
        /// Detail supplied by the activation port.
        detail: String,
    },
    /// Channel activation failed.
    ChannelActivationFailed {
        /// Safe error text from the activation attempt.
        error: String,
    },
    /// The tool activated with its own detail message.
    ToolActivated {
        /// Detail supplied by the activation port.
        detail: String,
    },
    /// The tool activated and an OAuth flow should continue in the browser.
    ToolAwaitingOAuth,
    /// The tool activated, but starting or checking authentication failed.
    ToolActivatedAuthFailed {
        /// Safe error text from the authentication attempt.
        error: String,
    },
    /// Tool activation failed.
    ToolActivationFailed,
    /// The extension kind has no activation path.
    Saved,
}

/// Inputs for a completed submission result.
pub(super) struct CompletedSetup {
    pub outcomes: Vec<FieldOutcomeReport>,
    pub snapshot: SetupSnapshot,
    pub outcome: CompletedOutcome,
    pub activated: bool,
    pub auth_url: Option<String>,
    pub credentials_changed: bool,
}

/// Inputs for a failed OAuth-grant cleanup result.
pub(super) struct GrantCleanupFailure {
    pub outcomes: Vec<FieldOutcomeReport>,
    pub snapshot: SetupSnapshot,
    pub credentials_changed: bool,
    pub error: String,
}

/// Result of executing one setup submission.
#[derive(Clone, Debug)]
pub struct SetupApplication {
    pub(super) outcomes: Vec<FieldOutcomeReport>,
    pub(super) snapshot: SetupSnapshot,
    /// Whether the post-write snapshot could be read.
    pub(super) readiness_known: bool,
    pub(super) activated: bool,
    pub(super) auth_url: Option<String>,
    pub(super) kind: SetupOutcomeKind,
    pub(super) completed: Option<CompletedOutcome>,
    pub(super) credentials_changed: bool,
    /// Store error text when the read-back failed; safe to surface.
    pub(super) error: Option<String>,
}

impl SetupApplication {
    /// The post-write state could not be read back.
    pub(crate) fn state_unknown(
        outcomes: Vec<FieldOutcomeReport>,
        credentials_changed: bool,
        error: String,
    ) -> Self {
        Self {
            outcomes,
            snapshot: SetupSnapshot::unknown(),
            readiness_known: false,
            activated: false,
            auth_url: None,
            kind: SetupOutcomeKind::StateUnknown,
            completed: None,
            credentials_changed,
            error: Some(error),
        }
    }

    /// At least one write outcome is ambiguous.
    pub(crate) fn partial(
        outcomes: Vec<FieldOutcomeReport>,
        snapshot: SetupSnapshot,
        credentials_changed: bool,
    ) -> Self {
        Self {
            outcomes,
            snapshot,
            readiness_known: true,
            activated: false,
            auth_url: None,
            kind: SetupOutcomeKind::Partial,
            completed: None,
            credentials_changed,
            error: None,
        }
    }

    /// The previous OAuth grant could not be cleared.
    pub(super) fn grant_cleanup_failed(input: GrantCleanupFailure) -> Self {
        Self {
            outcomes: input.outcomes,
            snapshot: input.snapshot,
            readiness_known: true,
            activated: false,
            auth_url: None,
            kind: SetupOutcomeKind::GrantCleanupFailed {
                error: input.error.clone(),
            },
            completed: None,
            credentials_changed: input.credentials_changed,
            error: Some(input.error),
        }
    }

    /// The submission completed and its activation result is recorded.
    pub(super) fn completed(input: CompletedSetup) -> Self {
        Self {
            outcomes: input.outcomes,
            snapshot: input.snapshot,
            readiness_known: true,
            activated: input.activated,
            auth_url: input.auth_url,
            kind: SetupOutcomeKind::Completed,
            completed: Some(input.outcome),
            credentials_changed: input.credentials_changed,
            error: None,
        }
    }

    /// Per-field outcomes in execution order.
    ///
    /// # Returns
    ///
    /// One report per submitted field, in the order the effects ran. A report
    /// may carry a failed, indeterminate, or skipped outcome.
    pub fn outcomes(&self) -> &[FieldOutcomeReport] {
        &self.outcomes
    }

    /// Status recomputed from the stores after execution.
    ///
    /// # Returns
    ///
    /// The read-back snapshot. Its readiness is only trustworthy when
    /// [`Self::readiness_known`] is `true`.
    pub fn snapshot(&self) -> &SetupSnapshot {
        &self.snapshot
    }

    /// Whether the extension was activated.
    ///
    /// # Returns
    ///
    /// `true` only when activation ran and the extension is live.
    pub fn activated(&self) -> bool {
        self.activated
    }

    /// Whether the post-write state could be read back.
    ///
    /// # Returns
    ///
    /// `false` when the completion snapshot could not be read; `ready` is then
    /// not a trustworthy answer.
    pub fn readiness_known(&self) -> bool {
        self.readiness_known
    }

    /// The read-back failure, when there was one.
    ///
    /// # Returns
    ///
    /// The value-free failure text when the post-write state could not be
    /// read; `None` otherwise.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the submission completed without an ambiguous outcome.
    ///
    /// # Returns
    ///
    /// `false` when the read-back failed or any field outcome is failed,
    /// indeterminate, or skipped. Callers must not report success without
    /// this.
    pub fn succeeded(&self) -> bool {
        self.readiness_known
            && self.error.is_none()
            && !self
                .outcomes
                .iter()
                .any(|report| report.outcome().is_ambiguous())
    }

    /// OAuth URL to complete, when activation started one.
    ///
    /// # Returns
    ///
    /// The provider URL when the submission began an OAuth flow; `None`
    /// otherwise.
    pub fn auth_url(&self) -> Option<&str> {
        self.auth_url.as_deref()
    }

    /// The value-free outcome kind.
    ///
    /// # Returns
    ///
    /// The completion classification the transport renders into a message.
    pub fn kind(&self) -> &SetupOutcomeKind {
        &self.kind
    }

    /// The value-free completion summary, when the submission completed.
    ///
    /// # Returns
    ///
    /// `Some` only for a completed submission; `None` for partial, unknown, or
    /// failed outcomes.
    pub fn completed_outcome(&self) -> Option<&CompletedOutcome> {
        self.completed.as_ref()
    }

    /// The stable, value-free category for a submission that did not fully
    /// succeed, or `None` when it did.
    ///
    /// # Returns
    ///
    /// `state_unknown`, `write_indeterminate`, `write_failed`, or
    /// `grant_cleanup_failed` for an unsuccessful submission.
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
        if self
            .outcomes
            .iter()
            .any(|report| report.outcome() == FieldOutcome::Failed)
        {
            return Some("write_failed");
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
    ///
    /// # Returns
    ///
    /// `true` when a credential write was attempted, including one whose
    /// acknowledgement was lost.
    pub fn credentials_changed(&self) -> bool {
        self.credentials_changed
    }
}
