//! Effect execution for validated setup submissions.
//!
//! Each effect records its own outcome; an ambiguous write stops later
//! effects, which are reported as skipped.

use crate::extensions::setup::{
    BindingScope, CredentialName, EndpointKind, EndpointName, EndpointUrl, FieldKey, PlannedEffect,
    SetupPlan,
};
use crate::secrets::CreateSecretParams;

use super::ExtensionManager;
use super::setup_apply::{FieldOutcome, FieldOutcomeReport};

pub(super) struct Execution {
    pub(super) outcomes: Vec<FieldOutcomeReport>,
    pub(super) wrote_secret: bool,
    /// A credential write failed in a way that may still have committed.
    pub(super) possibly_wrote_secret: bool,
    pub(super) stopped: bool,
}

impl Execution {
    pub(super) fn new() -> Self {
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
        self.outcomes.push(FieldOutcomeReport::new(field, outcome));
    }
}

impl ExtensionManager {
    pub(super) async fn run_effects(
        &self,
        name: &str,
        plan: &SetupPlan,
        execution: &mut Execution,
    ) {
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
        execution.outcomes.push(FieldOutcomeReport::new(
            effect.field_key(),
            FieldOutcome::Skipped,
        ));
    }
}
