//! Execution of validated setup submissions.
//!
//! Planning happens before any write. Every effect then executes in order and
//! records its own outcome; a failure stops later effects and marks them
//! skipped, so a response never claims success for work that did not run.
//! Mutations whose acknowledgement was lost are reported as indeterminate
//! rather than as failures, because the store may already have committed.

use tracing::Instrument;

use crate::extensions::ExtensionError;
use crate::extensions::setup::{
    FieldKey, ProviderValidationError, SetupOperation, SetupPlan, plan_setup,
};
use std::sync::Arc;

use super::ExtensionManager;
use super::setup_effects::Execution;
use super::setup_result::{CompletedSetup, GrantCleanupFailure, SetupApplication};
use super::setup_schema::setup_rejection;

/// Map a provider-port failure to the setup contract's typed error.
fn provider_rejection(error: ProviderValidationError) -> ExtensionError {
    match error {
        ProviderValidationError::Rejected { category, field } => ExtensionError::SetupRejected {
            category,
            field: Some(field),
        },
        ProviderValidationError::Unavailable(detail) => ExtensionError::Other(detail),
    }
}

/// Bounded telemetry outcome for a submission that failed before effects.
fn submission_failure_outcome(error: &ExtensionError) -> &'static str {
    match error {
        ExtensionError::SetupRejected { .. } => "rejected",
        _ => "unavailable",
    }
}

/// What happened to one declared field during a submission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldOutcome {
    /// The value was written and acknowledged.
    Stored,
    /// A blank secret submission left the stored value unchanged.
    Kept,
    /// The binding was removed and acknowledged.
    Cleared,
    /// The write was refused before it could commit.
    Failed,
    /// The write may or may not have committed.
    Indeterminate,
    /// The effect did not run because an earlier effect failed.
    Skipped,
}

impl FieldOutcome {
    /// Stable, value-free label for responses and logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stored => "stored",
            Self::Kept => "kept",
            Self::Cleared => "cleared",
            Self::Failed => "failed",
            Self::Indeterminate => "indeterminate",
            Self::Skipped => "skipped",
        }
    }

    /// Whether the outcome leaves the field's stored state ambiguous.
    pub fn is_ambiguous(self) -> bool {
        matches!(self, Self::Failed | Self::Indeterminate)
    }
}

/// Outcome recorded for one declared field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldOutcomeReport {
    field: FieldKey,
    outcome: FieldOutcome,
}

impl FieldOutcomeReport {
    /// Record one outcome for a field.
    pub(super) fn new(field: FieldKey, outcome: FieldOutcome) -> Self {
        Self { field, outcome }
    }

    /// The declaration this outcome concerns.
    pub fn field(&self) -> &FieldKey {
        &self.field
    }

    /// What happened to it.
    pub fn outcome(&self) -> FieldOutcome {
        self.outcome
    }
}

/// Mutable accumulator while effects execute.
impl ExtensionManager {
    /// The per-extension lock guarding setup writes and removal cleanup.
    pub(super) async fn setup_lock(&self, name: &str) -> Arc<tokio::sync::Mutex<()>> {
        let key = format!("{}:{name}", self.user_id);
        let mut locks = self.setup_locks.lock().await;
        // Reclaim entries whose last holder and waiters have gone. A live
        // mutex keeps a strong reference in the caller, so this never removes
        // one that is held or awaited.
        locks.retain(|_, weak| weak.strong_count() > 0);
        if let Some(lock) = locks.get(&key).and_then(std::sync::Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        locks.insert(key, Arc::downgrade(&lock));
        lock
    }

    /// Validate, execute, and report one setup submission.
    ///
    /// The declaration set is read first, then every operation is validated by
    /// the pure planner. A rejected batch therefore produces no effects. The
    /// returned snapshot is always re-read from the stores.
    ///
    /// Setup submission and removal cleanup are serialized by a process-local
    /// lock. Multi-instance deployments need database-level serialization
    /// (ADR 0017).
    ///
    /// # Parameters
    ///
    /// - `name` is the installed extension receiving the submission.
    /// - `operations` is the submitted secret and endpoint operations.
    ///
    /// # Returns
    ///
    /// `Ok(SetupApplication)` even when the submission failed, was
    /// indeterminate, or could not be read back. Callers must inspect
    /// [`SetupApplication::succeeded`], [`SetupApplication::category`],
    /// [`SetupApplication::outcomes`], and
    /// [`SetupApplication::readiness_known`] before reporting success.
    ///
    /// # Errors
    ///
    /// A rejected plan, provider rejection, or pre-write obligation failure is
    /// returned before any effect executes.
    pub async fn apply_setup(
        &self,
        name: &str,
        operations: Vec<SetupOperation>,
    ) -> Result<SetupApplication, ExtensionError> {
        // One canonical identity for the lock key, snapshot, planned writes,
        // and binding scope. An exact installation wins over a cased alias.
        let started = std::time::Instant::now();
        let canonical = match self.resolve_installed(name).await {
            Ok((canonical, _kind)) => canonical,
            Err(error) => {
                super::setup_telemetry::record("submission", "rejected");
                super::setup_telemetry::record_duration("rejected", started.elapsed());
                return Err(error);
            }
        };
        let name = canonical.as_str();
        let result = self
            .apply_setup_inner(name, operations)
            .instrument(tracing::info_span!("endpoint_setup.apply", extension = %name))
            .await;
        let outcome = match &result {
            Ok(application) => application.category().unwrap_or("completed"),
            Err(ExtensionError::SetupRejected { .. }) => "rejected",
            Err(_) => "unavailable",
        };
        super::setup_telemetry::record_duration(outcome, started.elapsed());
        result
    }

    async fn apply_setup_inner(
        &self,
        name: &str,
        mut operations: Vec<SetupOperation>,
    ) -> Result<SetupApplication, ExtensionError> {
        // Serialize with removal's scope cleanup: a submission must not write
        // a binding after the extension's scope has been cleared. This lock is
        // process-local; multi-instance deployments need database-level
        // serialization (ADR 0017).
        let lock = self.setup_lock(name).await;
        let _guard = lock.lock().await;

        // Normalize provider-owned fields once, before validation and
        // planning, so the value that is validated is exactly the stored one.
        self.provider_validator.normalize(name, &mut operations);
        let plan = match self.prepare_setup(name, operations).await {
            Ok(plan) => plan,
            Err(error) => {
                super::setup_telemetry::record("submission", submission_failure_outcome(&error));
                return Err(error);
            }
        };

        let mut execution = Execution::new();
        self.run_effects(name, &plan, &mut execution).await;
        self.auto_generate_missing(name, &mut execution).await;

        // A written credential invalidates any existing OAuth grant, even
        // when this submission ends ambiguously or the read-back fails. An
        // endpoint-only edit leaves the grant alone. A failure to read the
        // marker after the write is treated as a failed cleanup so the
        // recorded outcomes survive and activation stays blocked.
        let grant_cleanup_error = match self.purge_grant_if_needed(name, &execution).await {
            Ok(error) => error,
            Err(error) => Some(error.to_string()),
        };

        self.settle_setup(name, execution, grant_cleanup_error)
            .await
    }

    /// Validate a submission and record its pre-write obligations.
    async fn prepare_setup(
        &self,
        name: &str,
        operations: Vec<SetupOperation>,
    ) -> Result<SetupPlan, ExtensionError> {
        let snapshot = self.setup_snapshot(name).await?;
        let plan = plan_setup(snapshot.declarations(), operations).map_err(setup_rejection)?;
        self.provider_validator
            .validate(name, plan.effects())
            .await
            .map_err(provider_rejection)?;
        // A crash after the write must leave a durable reason to purge the old
        // grant on the next submission or start.
        self.record_grant_obligation(name, &plan).await?;
        Ok(plan)
    }

    /// Re-read the stores and report the submission's final state.
    async fn settle_setup(
        &self,
        name: &str,
        execution: Execution,
        grant_cleanup_error: Option<String>,
    ) -> Result<SetupApplication, ExtensionError> {
        // Re-read from the stores. If that fails, the recorded outcomes are
        // still the truth about what was attempted, so keep them and report
        // the status as unknown rather than discarding the evidence.
        let snapshot = match self.setup_snapshot(name).await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                // The raw store error is not logged: it can carry values.
                tracing::warn!(
                    operation = "settle_setup",
                    extension = %name,
                    category = "state_unknown",
                    "Failed to read the setup state back"
                );
                super::setup_telemetry::record("read_back", "state_unknown");
                super::setup_telemetry::record("submission", "state_unknown");
                return Ok(SetupApplication::state_unknown(
                    execution.outcomes,
                    execution.wrote_secret,
                    error.to_string(),
                ));
            }
        };

        // An ambiguous write must never be followed by activation or by a
        // success message: the stored state is not established.
        if execution
            .outcomes
            .iter()
            .any(|r| r.outcome().is_ambiguous())
        {
            super::setup_telemetry::record("submission", "partial");
            return Ok(SetupApplication::partial(
                execution.outcomes,
                snapshot,
                execution.wrote_secret,
            ));
        }

        // A failed grant purge must stop authentication from starting with a
        // token issued for the old credential.
        if let Some(error) = grant_cleanup_error {
            super::setup_telemetry::record("submission", "grant_cleanup_failed");
            return Ok(SetupApplication::grant_cleanup_failed(
                GrantCleanupFailure {
                    outcomes: execution.outcomes,
                    snapshot,
                    credentials_changed: execution.wrote_secret,
                    error,
                },
            ));
        }

        let finished = self
            .finish_setup(name, &snapshot, execution.wrote_secret)
            .await;

        super::setup_telemetry::record("submission", "completed");
        Ok(SetupApplication::completed(CompletedSetup {
            outcomes: execution.outcomes,
            snapshot,
            outcome: finished.outcome,
            activated: finished.activated,
            auth_url: finished.auth_url,
            credentials_changed: execution.wrote_secret,
        }))
    }
}
