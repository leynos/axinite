//! Setup declarations and current state for one installed extension.
//!
//! A snapshot pairs the manifest's typed declarations with the state read
//! from the secrets store and the endpoint-binding store. It is the single
//! source of truth for readiness: a field is satisfied only when the stores
//! say so, and a store failure is an error rather than an empty answer.

use crate::extensions::setup::{BindingScope, EndpointStatus, SetupField, SetupOperation};
use crate::extensions::{ExtensionError, ExtensionKind, ToolAuthState};
use crate::secrets::SecretError;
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
    pub async fn setup_snapshot(&self, name: &str) -> Result<SetupSnapshot, ExtensionError> {
        let kind = self.determine_installed_kind(name).await?;
        let (declarations, auth) = match kind {
            ExtensionKind::WasmChannel => (self.channel_declarations(name).await?, None),
            ExtensionKind::WasmTool => self.tool_declarations_and_auth(name).await?,
            _ => (Vec::new(), None),
        };
        let secrets = self.secret_statuses(&declarations).await?;
        let endpoints = self.endpoint_state_list(name, &declarations).await?;
        Ok(SetupSnapshot {
            kind,
            declarations,
            secrets,
            endpoints,
            auth,
        })
    }

    /// Combined readiness: declarations satisfied and auth requirements met.
    ///
    /// Endpoint declarations are always checked, including for tools with an
    /// auth section. A tool or channel with no auth configuration has no
    /// authentication requirement; one with an auth section needs a usable
    /// token. This is the public readiness result; activation is gated
    /// separately so an OAuth flow can start after a submission.
    pub async fn setup_readiness(&self, name: &str) -> Result<bool, ExtensionError> {
        let snapshot = self.setup_snapshot(name).await?;
        self.setup_readiness_from(name, &snapshot).await
    }

    /// Combined readiness for an already-read snapshot.
    ///
    /// Callers that project fields from a snapshot use this so one response
    /// cannot mix readiness from a second read with fields from the first.
    pub async fn setup_readiness_from(
        &self,
        name: &str,
        snapshot: &SetupSnapshot,
    ) -> Result<bool, ExtensionError> {
        if !snapshot.endpoints_ready() {
            return Ok(false);
        }
        let kind = self.determine_installed_kind(name).await?;
        Ok(match kind {
            ExtensionKind::WasmTool => self.tool_credentials_ready(name, snapshot).await?,
            ExtensionKind::WasmChannel => snapshot.secrets_ready(),
            _ => true,
        })
    }

    /// Whether a tool's credential requirement is met.
    ///
    /// The auth requirement comes from the same snapshot as the declarations.
    /// An auth section is token-authoritative only for *OAuth* credentials:
    /// the access token satisfies the intermediate client fields, but any
    /// unrelated required setup secret (for example an API key) must still be
    /// stored. Without an auth section, every required declared secret must be
    /// stored.
    async fn tool_credentials_ready(
        &self,
        name: &str,
        snapshot: &SetupSnapshot,
    ) -> Result<bool, ExtensionError> {
        let Some(auth) = snapshot.auth() else {
            return Ok(snapshot.secrets_ready());
        };
        Ok(
            auth_satisfied(self.auth_requirement_state(name, auth).await?)
                && non_oauth_credentials_ready(snapshot),
        )
    }

    /// Whether activation's declaration gate is met.
    ///
    /// This is the declaration half of readiness: endpoints are always
    /// checked, but authentication is not required, because a tool with an
    /// auth section may need activation before its OAuth flow starts. A tool
    /// with an auth section does not newly require intermediate client
    /// credentials; one without an auth section needs its declared secrets.
    pub async fn activation_ready(&self, name: &str) -> Result<bool, ExtensionError> {
        let snapshot = self.setup_snapshot(name).await?;
        self.activation_ready_from(name, &snapshot).await
    }

    pub(super) async fn activation_ready_from(
        &self,
        name: &str,
        snapshot: &SetupSnapshot,
    ) -> Result<bool, ExtensionError> {
        if !snapshot.endpoints_ready() {
            return Ok(false);
        }
        let kind = self.determine_installed_kind(name).await?;
        Ok(match kind {
            ExtensionKind::WasmTool => tool_credentials_present(snapshot),
            ExtensionKind::WasmChannel => snapshot.secrets_ready(),
            _ => true,
        })
    }

    /// Build the setup snapshot and then plan the operations against it.
    pub async fn plan_submission(
        &self,
        name: &str,
        operations: Vec<SetupOperation>,
    ) -> Result<crate::extensions::setup::SetupPlan, ExtensionError> {
        let snapshot = self.setup_snapshot(name).await?;
        crate::extensions::setup::plan_setup(snapshot.declarations(), operations)
            .map_err(setup_rejection)
    }

    pub(super) async fn setup_declarations(
        &self,
        name: &str,
        kind: ExtensionKind,
    ) -> Result<Vec<SetupField>, ExtensionError> {
        match kind {
            ExtensionKind::WasmChannel => self.channel_declarations(name).await,
            ExtensionKind::WasmTool => Ok(self.tool_declarations_and_auth(name).await?.0),
            _ => Ok(Vec::new()),
        }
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

    /// Auth readiness for a tool's declared requirement.
    ///
    /// A store read failure is an error, not "no token": an unreadable backend
    /// must not report Ready from an environment token.
    pub(super) async fn auth_requirement_state(
        &self,
        name: &str,
        auth: &AuthRequirement,
    ) -> Result<ToolAuthState, ExtensionError> {
        // A pending purge means the stored token belongs to the credential
        // that was replaced, even though the row still exists.
        if auth.has_oauth && self.oauth_purge_pending(name).await? {
            return Ok(ToolAuthState::NeedsAuth);
        }
        let stored = match self.secrets.get(&self.user_id, &auth.secret_name).await {
            Ok(_) => true,
            Err(SecretError::NotFound(_) | SecretError::Expired) => false,
            Err(_) => {
                return Err(ExtensionError::Other(
                    "Credential storage is unavailable".to_string(),
                ));
            }
        };
        let has_token = stored
            || auth.env_var.as_ref().is_some_and(|variable| {
                env_token_present(variable, |name| {
                    #[expect(clippy::disallowed_methods, reason = "FIXME: migrate to EnvContext, see https://github.com/leynos/axinite/issues/333")]
                    std::env::var(name)
                })
            });
        Ok(if has_token {
            ToolAuthState::Ready
        } else if auth.has_oauth {
            ToolAuthState::NeedsAuth
        } else {
            ToolAuthState::NeedsSetup
        })
    }
}

/// Whether an environment variable holds a non-empty token.
fn env_token_present(
    variable: &str,
    lookup: impl FnOnce(&str) -> Result<String, std::env::VarError>,
) -> bool {
    lookup(variable).is_ok_and(|value| !value.trim().is_empty())
}

/// Whether a tool's declared credentials are present for activation.
///
/// An auth section means the access token is not required before its OAuth
/// flow starts, but non-OAuth required secrets still are.
fn tool_credentials_present(snapshot: &SetupSnapshot) -> bool {
    if snapshot.auth().is_some() {
        non_oauth_credentials_ready(snapshot)
    } else {
        snapshot.secrets_ready()
    }
}

/// Whether an auth state satisfies readiness.
///
/// `NoAuth` means the extension declares no authentication requirement, so it
/// is satisfied. `NeedsAuth` and `NeedsSetup` are not.
fn auth_satisfied(state: ToolAuthState) -> bool {
    matches!(state, ToolAuthState::Ready | ToolAuthState::NoAuth)
}

/// Whether every required declared secret that the auth section does not cover
/// is stored.
///
/// OAuth client fields are intermediate and may be resolved by the auth flow;
/// other required secrets remain setup obligations even when a token exists.
pub(super) fn non_oauth_credentials_ready(snapshot: &SetupSnapshot) -> bool {
    let has_oauth = snapshot.auth().is_some_and(|auth| auth.has_oauth);
    snapshot.declarations().iter().all(|field| match field {
        SetupField::Secret(secret) if required_non_oauth_secret(secret, has_oauth) => {
            snapshot.secret_provided(&secret.name) == Some(true)
        }
        _ => true,
    })
}

/// Whether a declared secret remains a setup obligation outside OAuth.
fn required_non_oauth_secret(
    secret: &crate::extensions::setup::SecretField,
    has_oauth: bool,
) -> bool {
    if secret.optional {
        return false;
    }
    if !has_oauth {
        return true;
    }
    !super::oauth_flow::is_oauth_client_field(secret.name.as_str())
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

#[cfg(test)]
mod tests {
    //! Readiness helper tests.

    use super::env_token_present;

    #[test]
    fn an_empty_environment_token_is_not_a_token() {
        assert!(!env_token_present("AXINITE_TEST_TOKEN", |_| {
            Ok(String::new())
        }));
        assert!(!env_token_present("AXINITE_TEST_TOKEN", |_| {
            Ok("   ".to_string())
        }));
        assert!(env_token_present("AXINITE_TEST_TOKEN", |_| {
            Ok("value".to_string())
        }));
        assert!(!env_token_present("AXINITE_TEST_TOKEN", |_| {
            Err(std::env::VarError::NotPresent)
        }));
    }
}
