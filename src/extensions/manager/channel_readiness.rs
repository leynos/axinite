//! Setup-readiness helpers for tool and channel activation.
//!
//! Kept apart from `channel_state` so each module stays inside the size budget.
//! The rules here mirror `SetupSnapshot`: required fields must be satisfied,
//! optional endpoints may be absent, and a stale or corrupt binding blocks
//! readiness even when optional.

use crate::extensions::ToolAuthState;

use super::ExtensionManager;

impl ExtensionManager {
    /// Auth readiness from the normalized setup declarations.
    ///
    /// The declaration list is the same one the setup service uses, so a
    /// required endpoint or typed secret blocks readiness exactly as it does
    /// in the setup panel.
    pub(super) async fn setup_declarations_state(
        &self,
        name: &str,
        cap_file: &crate::tools::wasm::CapabilitiesFile,
    ) -> ToolAuthState {
        let Some(setup) = &cap_file.setup else {
            return ToolAuthState::NoAuth;
        };
        let Ok(declarations) =
            crate::extensions::setup::normalize_tool_setup(&setup.required_secrets, &setup.fields)
        else {
            return ToolAuthState::NeedsSetup;
        };
        if declarations.is_empty() {
            return ToolAuthState::NoAuth;
        }
        if !self.required_secrets_present(&declarations, cap_file).await {
            return ToolAuthState::NeedsSetup;
        }
        if declares_endpoint(&declarations) {
            return self.endpoint_declarations_state(name, cap_file).await;
        }
        ToolAuthState::Ready
    }

    /// Whether every required, non-auto-resolved credential is stored.
    async fn required_secrets_present(
        &self,
        declarations: &[crate::extensions::setup::SetupField],
        cap_file: &crate::tools::wasm::CapabilitiesFile,
    ) -> bool {
        let destinations: Vec<String> = declarations
            .iter()
            .filter_map(|field| match field {
                crate::extensions::setup::SetupField::Secret(secret)
                    if !secret.optional
                        && !Self::is_auto_resolved_oauth_field(secret.name.as_str(), cap_file) =>
                {
                    Some(secret.name.destination())
                }
                _ => None,
            })
            .collect();
        futures::future::join_all(
            destinations
                .iter()
                .map(|destination| self.secrets.exists(&self.user_id, destination)),
        )
        .await
        .into_iter()
        .all(|result| result.unwrap_or(false))
    }

    /// Endpoint readiness from the declaration set.
    async fn endpoint_declarations_state(
        &self,
        name: &str,
        cap_file: &crate::tools::wasm::CapabilitiesFile,
    ) -> ToolAuthState {
        let Some(setup) = &cap_file.setup else {
            return ToolAuthState::NoAuth;
        };
        let Ok(declarations) =
            crate::extensions::setup::normalize_tool_setup(&setup.required_secrets, &setup.fields)
        else {
            return ToolAuthState::NeedsSetup;
        };
        let Some(service) = &self.endpoint_bindings else {
            return ToolAuthState::NeedsSetup;
        };
        let scope = crate::extensions::setup::BindingScope::new(&self.user_id, name);
        let Ok(statuses) = service.statuses(&scope, &declarations).await else {
            return ToolAuthState::NeedsSetup;
        };
        if required_endpoints_configured(&statuses, &declarations) {
            ToolAuthState::Ready
        } else {
            ToolAuthState::NeedsSetup
        }
    }

    /// Auth readiness when the tool declares an auth section: driven by the
    /// presence of the access token (stored secret or env var).
    pub(super) async fn auth_section_state(
        &self,
        auth: &crate::tools::wasm::AuthCapabilitySchema,
    ) -> ToolAuthState {
        let has_token = self
            .secrets
            .exists(&self.user_id, &auth.secret_name)
            .await
            .unwrap_or(false)
            || auth.env_var.as_ref().is_some_and(|v| {
                {
                    #[expect(clippy::disallowed_methods, reason = "FIXME: migrate to EnvContext, see https://github.com/leynos/axinite/issues/333")]
                    std::env::var(v)
                }
                .is_ok()
            });
        if has_token {
            ToolAuthState::Ready
        } else if auth.oauth.is_some() {
            ToolAuthState::NeedsAuth
        } else {
            ToolAuthState::NeedsSetup
        }
    }
}

/// Whether every endpoint declaration is satisfied.
///
/// Mirrors `SetupSnapshot`: a required endpoint must be configured, an
/// optional one may be absent, and a stale or corrupt binding blocks readiness
/// even when the field is optional.
fn required_endpoints_configured(
    statuses: &[crate::extensions::setup::EndpointStatus],
    declarations: &[crate::extensions::setup::SetupField],
) -> bool {
    statuses.iter().all(|status| {
        let optional = declarations.iter().any(|field| {
            matches!(
                field,
                crate::extensions::setup::SetupField::Endpoint(endpoint)
                    if endpoint.optional && endpoint.name == *status.field()
            )
        });
        match status.state() {
            crate::extensions::setup::EndpointState::Configured => true,
            crate::extensions::setup::EndpointState::Missing => optional,
            _ => false,
        }
    })
}

/// Whether the declarations include an endpoint field.
fn declares_endpoint(declarations: &[crate::extensions::setup::SetupField]) -> bool {
    declarations
        .iter()
        .any(|field| matches!(field, crate::extensions::setup::SetupField::Endpoint(_)))
}
