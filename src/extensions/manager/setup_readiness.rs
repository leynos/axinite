//! Setup readiness and activation policy for one installed extension.
//!
//! Readiness is projected from one snapshot so a response cannot mix a second
//! store read with fields from the first. A store failure is an error, never
//! an empty "not ready" answer.

use crate::extensions::{ExtensionError, ExtensionKind, ToolAuthState};
use crate::secrets::SecretError;

use super::ExtensionManager;
use super::setup_schema::{AuthRequirement, SetupSnapshot};

impl ExtensionManager {
    /// Combined readiness: declarations satisfied and auth requirements met.
    ///
    /// Endpoint declarations are always checked, including for tools with an
    /// auth section. A tool or channel with no auth configuration has no
    /// authentication requirement; one with an auth section needs a usable
    /// token. This is the public readiness result; activation is gated
    /// separately so an OAuth flow can start after a submission.
    ///
    /// # Parameters
    ///
    /// - `name` is the installed extension whose readiness is read.
    ///
    /// # Returns
    ///
    /// `true` when every endpoint and credential requirement is satisfied.
    ///
    /// # Errors
    ///
    /// A store, manifest, or repository failure is returned rather than
    /// reported as unready.
    pub async fn setup_readiness(&self, name: &str) -> Result<bool, ExtensionError> {
        let snapshot = self.setup_snapshot(name).await?;
        self.setup_readiness_from(name, &snapshot).await
    }

    /// Combined readiness for an already-read snapshot.
    ///
    /// Callers that project fields from a snapshot use this so one response
    /// cannot mix readiness from a second read with fields from the first.
    ///
    /// # Parameters
    ///
    /// - `name` is the installed extension being configured.
    /// - `snapshot` is the declaration and store state to project.
    ///
    /// # Returns
    ///
    /// `true` when the snapshot satisfies readiness.
    ///
    /// # Errors
    ///
    /// A credential or purge-marker read failure is returned.
    pub async fn setup_readiness_from(
        &self,
        name: &str,
        snapshot: &SetupSnapshot,
    ) -> Result<bool, ExtensionError> {
        if !snapshot.endpoints_ready() {
            return Ok(false);
        }
        let kind = snapshot.kind();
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
    ///
    /// # Parameters
    ///
    /// - `name` is the installed extension to check.
    ///
    /// # Returns
    ///
    /// `true` when activation's declaration gate is satisfied.
    ///
    /// # Errors
    ///
    /// A manifest, store, or repository failure is returned.
    pub async fn activation_ready(&self, name: &str) -> Result<bool, ExtensionError> {
        let snapshot = self.setup_snapshot(name).await?;
        self.activation_ready_from(name, &snapshot).await
    }

    pub(super) async fn activation_ready_from(
        &self,
        _name: &str,
        snapshot: &SetupSnapshot,
    ) -> Result<bool, ExtensionError> {
        if !snapshot.endpoints_ready() {
            return Ok(false);
        }
        let kind = snapshot.kind();
        Ok(match kind {
            ExtensionKind::WasmTool => tool_credentials_present(snapshot),
            ExtensionKind::WasmChannel => snapshot.secrets_ready(),
            _ => true,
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
            || env_token_present(
                auth.env_var
                    .as_deref()
                    .and_then(|variable| self.env_context.get(variable)),
            );
        Ok(if has_token {
            ToolAuthState::Ready
        } else if auth.has_oauth {
            ToolAuthState::NeedsAuth
        } else {
            ToolAuthState::NeedsSetup
        })
    }
}

/// Whether an environment value holds a non-empty token.
fn env_token_present(value: Option<&str>) -> bool {
    value.is_some_and(|value| !value.trim().is_empty())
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
        crate::extensions::setup::SetupField::Secret(secret)
            if required_non_oauth_secret(secret, has_oauth) =>
        {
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

#[cfg(test)]
mod tests {
    //! Readiness helper tests.

    #[test]
    fn an_empty_environment_token_is_not_a_token() {
        assert!(!super::env_token_present(Some("")));
        assert!(!super::env_token_present(Some("   ")));
        assert!(super::env_token_present(Some("value")));
        assert!(!super::env_token_present(None));
    }
}
