//! Execution of validated setup submissions.
//!
//! Planning happens before any write. Every effect then executes in order and
//! records its own outcome; a failure stops later effects and marks them
//! skipped, so a response never claims success for work that did not run.
//! Mutations whose acknowledgement was lost are reported as indeterminate
//! rather than as failures, because the store may already have committed.

use crate::extensions::setup::{
    BindingScope, CredentialName, EndpointKind, EndpointName, EndpointUrl, FieldKey, PlannedEffect,
    SetupOperation, SetupPlan, plan_setup,
};
use crate::extensions::{ExtensionError, ExtensionKind};
use crate::secrets::CreateSecretParams;
use std::sync::Arc;

use super::ExtensionManager;
use super::setup_result::{CompletedSetup, GrantCleanupFailure, SetupApplication};
use super::setup_schema::setup_rejection;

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
pub(super) struct Execution {
    pub(super) outcomes: Vec<FieldOutcomeReport>,
    pub(super) wrote_secret: bool,
    /// A credential write failed in a way that may still have committed.
    pub(super) possibly_wrote_secret: bool,
    pub(super) stopped: bool,
}

impl Execution {
    fn new() -> Self {
        Self {
            outcomes: Vec::new(),
            wrote_secret: false,
            possibly_wrote_secret: false,
            stopped: false,
        }
    }

    pub(super) fn record(&mut self, field: FieldKey, outcome: FieldOutcome) {
        super::setup_telemetry::record("effect", outcome.as_str());
        if outcome == FieldOutcome::Stored && matches!(field, FieldKey::Secret(_)) {
            // Generated channel secrets are recorded here too; a stored
            // credential is a credential change regardless of who wrote it.
            self.wrote_secret = true;
        }
        if outcome.is_ambiguous() {
            self.stopped = true;
        }
        self.outcomes.push(FieldOutcomeReport { field, outcome });
    }
}

impl ExtensionManager {
    /// The per-extension lock guarding setup writes and removal cleanup.
    pub(super) async fn setup_lock(&self, name: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.setup_locks.lock().await;
        locks
            .entry(format!("{}:{name}", self.user_id))
            .or_default()
            .clone()
    }

    /// Validate, execute, and report one setup submission.
    ///
    /// The declaration set is read first, then every operation is validated by
    /// the pure planner. A rejected batch therefore produces no effects. The
    /// returned snapshot is always re-read from the stores.
    pub async fn apply_setup(
        &self,
        name: &str,
        mut operations: Vec<SetupOperation>,
    ) -> Result<SetupApplication, ExtensionError> {
        // Serialize with removal's scope cleanup: a submission must not write
        // a binding after the extension's scope has been cleared.
        let lock = self.setup_lock(name).await;
        let _guard = lock.lock().await;

        // Normalize provider tokens once, before validation and planning, so
        // the value that is validated is exactly the value that is stored.
        super::setup_provider::normalize_submitted_token(name, &mut operations);
        let snapshot = self.setup_snapshot(name).await?;
        let plan = plan_setup(snapshot.declarations(), operations).map_err(setup_rejection)?;
        self.validate_provider_credentials(name, plan.effects())
            .await?;

        let mut execution = Execution::new();
        self.run_effects(name, &plan, &mut execution).await;
        self.auto_generate_missing(name, &mut execution).await;

        // A written credential invalidates any existing OAuth grant, even
        // when this submission ends ambiguously or the read-back fails. An
        // endpoint-only edit leaves the grant alone.
        let grant_cleanup_error = self.purge_grant_if_needed(name, &execution).await;

        self.settle_setup(name, execution, grant_cleanup_error)
            .await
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
                return Ok(SetupApplication::state_unknown(
                    name,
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
            return Ok(SetupApplication::partial(
                name,
                execution.outcomes,
                snapshot,
                execution.wrote_secret,
            ));
        }

        // A failed grant purge must stop authentication from starting with a
        // token issued for the old credential.
        if let Some(error) = grant_cleanup_error {
            return Ok(SetupApplication::grant_cleanup_failed(
                GrantCleanupFailure {
                    outcomes: execution.outcomes,
                    snapshot,
                    credentials_changed: execution.wrote_secret,
                    name: name.to_string(),
                    error,
                },
            ));
        }

        let (message, activated, auth_url) = self
            .finish_setup(name, &snapshot, execution.wrote_secret)
            .await;

        Ok(SetupApplication::completed(CompletedSetup {
            outcomes: execution.outcomes,
            snapshot,
            message,
            activated,
            auth_url,
            credentials_changed: execution.wrote_secret,
        }))
    }

    /// Purge the grant when this submission may have changed a credential.
    async fn purge_grant_if_needed(&self, name: &str, execution: &Execution) -> Option<String> {
        let purge_pending = self.oauth_purge_pending(name).await;
        let wrote_secret =
            execution.wrote_secret || execution.possibly_wrote_secret || purge_pending;
        self.purge_grant_after_credential(name, wrote_secret).await
    }

    /// Purge the grant after a credential write, returning the safe error text
    /// on failure; endpoint-only submissions return `None`.
    async fn purge_grant_after_credential(&self, name: &str, wrote_secret: bool) -> Option<String> {
        if !wrote_secret {
            return None;
        }
        if !matches!(
            self.determine_installed_kind(name).await,
            Ok(ExtensionKind::WasmTool)
        ) {
            return None;
        }
        match self.purge_tool_oauth_tokens(name).await {
            Ok(()) => None,
            Err(error) => {
                super::setup_telemetry::warn_failure("grant_cleanup", name, None);
                Some(error.to_string())
            }
        }
    }

    async fn run_effects(&self, name: &str, plan: &SetupPlan, execution: &mut Execution) {
        for (index, effect) in plan.effects().iter().enumerate() {
            if execution.stopped {
                skip_effects(&plan.effects()[index..], execution);
                return;
            }
            self.apply_effect(name, effect, execution).await;
        }
    }

    async fn apply_effect(&self, name: &str, effect: &PlannedEffect, execution: &mut Execution) {
        match effect {
            PlannedEffect::WriteSecret { name: field, value } => {
                let secret = SecretSubmission { name: field, value };
                self.write_secret(name, &secret, execution).await;
            }
            PlannedEffect::KeepSecret { name: field } => {
                execution.record(FieldKey::Secret(field.clone()), FieldOutcome::Kept);
            }
            PlannedEffect::ReplaceEndpoint {
                name: field,
                kind,
                url,
            } => {
                let target = EndpointEffect {
                    name: field,
                    kind,
                    url,
                };
                self.replace_endpoint(name, &target, execution).await;
            }
            PlannedEffect::ClearEndpoint { name: field } => {
                self.clear_endpoint(name, field, execution).await;
            }
        }
    }

    async fn write_secret(
        &self,
        provider: &str,
        secret: &SecretSubmission<'_>,
        execution: &mut Execution,
    ) {
        let field = secret.name;
        let params = CreateSecretParams::new(field.as_str(), secret.value)
            .with_provider(provider.to_string());
        let outcome = match self.secrets.create(&self.user_id, params).await {
            Ok(_) => FieldOutcome::Stored,
            // The store may have committed before the acknowledgement was
            // lost, so the outcome is not reported as a definite failure and
            // the OAuth grant must still be treated as stale.
            Err(_) => {
                execution.possibly_wrote_secret = true;
                super::setup_telemetry::warn_failure(
                    "write_secret",
                    provider,
                    Some(field.as_str()),
                );
                FieldOutcome::Indeterminate
            }
        };
        execution.record(FieldKey::Secret(field.clone()), outcome);
    }

    async fn replace_endpoint(
        &self,
        extension: &str,
        target: &EndpointEffect<'_>,
        execution: &mut Execution,
    ) {
        let field = target.name;
        let Some(service) = &self.endpoint_bindings else {
            execution.record(FieldKey::Endpoint(field.clone()), FieldOutcome::Failed);
            return;
        };
        let scope = BindingScope::new(&self.user_id, extension);
        let identity = crate::extensions::setup::BindingIdentity {
            name: field.clone(),
            kind: target.kind.clone(),
            envelope_version: crate::extensions::setup::ENDPOINT_ENVELOPE_VERSION,
            policy_version: crate::extensions::setup::validation_policy_version(),
        };
        let outcome = match service.replace(&scope, &identity, target.url).await {
            Ok(_) => FieldOutcome::Stored,
            Err(crate::extensions::setup::BindingServiceError::EncryptionFailed { .. }) => {
                FieldOutcome::Failed
            }
            // Storage refused the write or its acknowledgement: treat both as
            // ambiguous rather than claiming the previous binding survives.
            Err(_) => {
                super::setup_telemetry::warn_failure(
                    "replace_endpoint",
                    extension,
                    Some(field.as_str()),
                );
                FieldOutcome::Indeterminate
            }
        };
        execution.record(FieldKey::Endpoint(field.clone()), outcome);
    }

    async fn clear_endpoint(
        &self,
        extension: &str,
        field: &EndpointName,
        execution: &mut Execution,
    ) {
        let Some(service) = &self.endpoint_bindings else {
            execution.record(FieldKey::Endpoint(field.clone()), FieldOutcome::Failed);
            return;
        };
        let scope = BindingScope::new(&self.user_id, extension);
        let outcome = match service.clear(&scope, field).await {
            Ok(_) => FieldOutcome::Cleared,
            // Clearing an absent binding is a success; a store error leaves
            // the stored state unknown.
            Err(_) => {
                super::setup_telemetry::warn_failure(
                    "clear_endpoint",
                    extension,
                    Some(field.as_str()),
                );
                FieldOutcome::Indeterminate
            }
        };
        execution.record(FieldKey::Endpoint(field.clone()), outcome);
    }
}

/// One submitted credential value, borrowed from the planned effect.
struct SecretSubmission<'a> {
    name: &'a CredentialName,
    value: &'a str,
}

/// One endpoint replacement, borrowed from the planned effect.
struct EndpointEffect<'a> {
    name: &'a EndpointName,
    kind: &'a EndpointKind,
    url: &'a EndpointUrl,
}

/// Mark every effect that did not run.
fn skip_effects(effects: &[PlannedEffect], execution: &mut Execution) {
    for effect in effects {
        execution.outcomes.push(FieldOutcomeReport {
            field: effect.field_key(),
            outcome: FieldOutcome::Skipped,
        });
    }
}
