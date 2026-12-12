//! Setup declarations and current state for one installed extension.
//!
//! A snapshot pairs the manifest's typed declarations with the state read
//! from the secrets store and the endpoint-binding store. It is the single
//! source of truth for readiness: a field is satisfied only when the stores
//! say so, and a store failure is an error rather than an empty answer.

use crate::extensions::setup::{BindingScope, EndpointStatus, SetupField};
use crate::extensions::{ExtensionError, ExtensionKind};
use crate::tools::wasm::CapabilitiesFile;

use super::ExtensionManager;
use super::setup_manifest::{normalize_channel_setup, normalize_tool_setup};

pub use super::setup_state::{
    AuthRequirement, BlockerReason, SecretStatus, SetupBlocker, SetupSnapshot,
};

impl ExtensionManager {
    /// Read the declarations and stored state for one installed extension.
    ///
    /// A repository or manifest failure is returned as an error: readiness is
    /// never inferred from an unreadable store.
    ///
    /// # Parameters
    ///
    /// - `name` is the installed extension whose state is read.
    ///
    /// # Returns
    ///
    /// The declarations paired with the current credential and endpoint state.
    ///
    /// # Errors
    ///
    /// Manifest loading, credential storage, or endpoint-binding storage
    /// failures are returned rather than reported as an empty snapshot.
    pub async fn setup_snapshot(&self, name: &str) -> Result<SetupSnapshot, ExtensionError> {
        let kind = self.determine_installed_kind(name).await?;
        let (declarations, auth) = match kind {
            ExtensionKind::WasmChannel => (self.channel_declarations(name).await?, None),
            ExtensionKind::WasmTool => self.tool_declarations_and_auth(name).await?,
            _ => (Vec::new(), None),
        };
        let secrets = self.secret_statuses(name, &declarations).await?;
        let endpoints = self.endpoint_state_list(name, &declarations).await?;
        Ok(SetupSnapshot {
            kind,
            declarations,
            secrets,
            endpoints,
            auth,
        })
    }

    async fn channel_declarations(&self, name: &str) -> Result<Vec<SetupField>, ExtensionError> {
        let Some(cap_file) = self.load_channel_capabilities(name).await? else {
            return Ok(Vec::new());
        };
        normalize_channel_setup(&cap_file.setup).map_err(setup_rejection)
    }

    /// Declarations and auth requirement for a tool, read from one manifest
    /// observation.
    ///
    /// Declarations exclude OAuth client fields the host resolves
    /// automatically. Readiness reads the auth requirement from this same
    /// result rather than re-reading the manifest.
    async fn tool_declarations_and_auth(
        &self,
        name: &str,
    ) -> Result<(Vec<SetupField>, Option<AuthRequirement>), ExtensionError> {
        let cap_path = self
            .wasm_tools_dir
            .join(format!("{name}.capabilities.json"));
        let Some(cap_file) = self.load_tool_capabilities(name).await else {
            // `load_tool_capabilities` collapses a missing file and an
            // unparsable one into `None`. Only the missing file has empty
            // declarations; an unreadable installed manifest must not be
            // reported as ready.
            if cap_path.exists() {
                return Err(ExtensionError::Other(format!(
                    "Capabilities file for '{name}' cannot be parsed"
                )));
            }
            return Ok((Vec::new(), None));
        };
        let auth = cap_file.auth.as_ref().map(AuthRequirement::from_schema);
        let Some(setup) = &cap_file.setup else {
            return Ok((Vec::new(), auth));
        };
        let declarations = normalize_tool_setup(&setup.required_secrets, &setup.fields)
            .map_err(setup_rejection)?;
        Ok((filter_auto_resolved(declarations, &cap_file), auth))
    }

    async fn secret_statuses(
        &self,
        name: &str,
        declarations: &[SetupField],
    ) -> Result<Vec<SecretStatus>, ExtensionError> {
        let mut statuses = Vec::new();
        for field in declarations {
            let SetupField::Secret(secret) = field else {
                continue;
            };
            // A live lookup, not mere row existence: an expired credential is
            // absent, while any other store failure remains an error.
            let provided = match self
                .secrets
                .get(&self.user_id, &secret.name.destination())
                .await
            {
                Ok(_) => true,
                Err(
                    crate::secrets::SecretError::NotFound(_) | crate::secrets::SecretError::Expired,
                ) => false,
                Err(_) => {
                    // The value and raw error are not logged.
                    tracing::warn!(
                        operation = "secret_status",
                        extension = %name,
                        category = "unavailable",
                        "Failed to read a stored credential"
                    );
                    super::setup_telemetry::record("secret_status", "unavailable");
                    return Err(ExtensionError::Other(
                        "Credential storage is unavailable".to_string(),
                    ));
                }
            };
            statuses.push(SecretStatus {
                name: secret.name.clone(),
                provided,
            });
        }
        Ok(statuses)
    }

    async fn endpoint_state_list(
        &self,
        name: &str,
        declarations: &[SetupField],
    ) -> Result<Vec<EndpointStatus>, ExtensionError> {
        let declares_endpoint = declarations
            .iter()
            .any(|field| matches!(field, SetupField::Endpoint(_)));
        if !declares_endpoint {
            return Ok(Vec::new());
        }
        let Some(service) = &self.endpoint_bindings else {
            return Err(ExtensionError::Other(
                "Endpoint binding storage is unavailable".to_string(),
            ));
        };
        let scope = BindingScope::new(&self.user_id, name);
        service.statuses(&scope, declarations).await.map_err(|e| {
            super::setup_telemetry::record("binding_store", "unavailable");
            ExtensionError::Other(e.to_string())
        })
    }
}

/// Drop declarations for OAuth client fields the host supplies itself.
fn filter_auto_resolved(
    declarations: Vec<SetupField>,
    cap_file: &CapabilitiesFile,
) -> Vec<SetupField> {
    declarations
        .into_iter()
        .filter(|field| match field {
            SetupField::Secret(secret) => {
                !ExtensionManager::is_auto_resolved_oauth_field(secret.name.as_str(), cap_file)
            }
            SetupField::Endpoint(_) => true,
        })
        .collect()
}

/// Turn a planning failure into the manager's typed rejection.
pub(super) fn setup_rejection(error: crate::extensions::setup::SetupError) -> ExtensionError {
    ExtensionError::SetupRejected {
        category: error.category(),
        field: error.field().map(ToString::to_string),
    }
}
