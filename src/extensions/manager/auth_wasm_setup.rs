//! OAuth setup-credential discovery for WASM tools.
//!
//! Split from `auth_wasm` so each module stays inside the repository's
//! module-length budget.

use super::ExtensionManager;
use super::auth_wasm::OAuthCredentialSources;
use crate::extensions::ExtensionError;

impl ExtensionManager {
    /// Find the setup secret names for OAuth client_id and client_secret.
    ///
    /// Reads the normalized declaration set, so a tool that declares its
    /// OAuth client credentials through the typed `fields` schema is found
    /// just as one using `required_secrets` is. Returns
    /// `(Option<(name, optional)>, Option<(name, optional)>)`.
    ///
    /// # Errors
    ///
    /// An unreadable or invalid capabilities file, or a manifest that
    /// normalization rejects, is returned rather than silently treated as a
    /// tool with no OAuth client credentials.
    pub(super) async fn find_setup_credential_names(
        &self,
        tool_name: &str,
    ) -> Result<(Option<(String, bool)>, Option<(String, bool)>), ExtensionError> {
        let Some(cap) = self.read_tool_capabilities(tool_name).await? else {
            return Ok((None, None));
        };
        let Some(setup) = &cap.setup else {
            return Ok((None, None));
        };

        // Typed `fields` are part of the same declaration set; reading only
        // `required_secrets` would miss a tool that declares its OAuth client
        // credentials through the typed schema.
        let declarations =
            super::setup_manifest::normalize_tool_setup(&setup.required_secrets, &setup.fields)
                .map_err(|error| {
                    ExtensionError::Other(format!(
                        "invalid setup declarations for '{tool_name}': {error}"
                    ))
                })?;

        let mut client_id_entry = None;
        let mut client_secret_entry = None;
        for field in &declarations {
            let crate::extensions::setup::SetupField::Secret(secret) = field else {
                continue;
            };
            let lower = secret.name.as_str().to_lowercase();
            match oauth_entry_kind(&lower) {
                Some(true) => {
                    client_id_entry = Some((secret.name.as_str().to_string(), secret.optional));
                }
                Some(false) => {
                    client_secret_entry = Some((secret.name.as_str().to_string(), secret.optional));
                }
                None => {}
            }
        }
        Ok((client_id_entry, client_secret_entry))
    }

    /// Check if OAuth client credentials (client_id / client_secret) require
    /// user input via the Setup tab. Returns `true` when at least one required
    /// credential cannot be resolved through the full chain:
    /// secrets store → inline → env var → builtin.
    ///
    /// # Errors
    ///
    /// A capabilities file that cannot be read or parsed, or setup
    /// declarations that normalization rejects, is returned rather than
    /// answered as "no setup credentials needed".
    pub(super) async fn needs_setup_credentials(
        &self,
        name: &str,
        auth: &crate::tools::wasm::AuthCapabilitySchema,
        oauth: &crate::tools::wasm::OAuthConfigSchema,
    ) -> Result<bool, ExtensionError> {
        let builtin = crate::cli::oauth_defaults::builtin_credentials(&auth.secret_name);
        let (id_entry, secret_entry) = self.find_setup_credential_names(name).await?;

        for (entry, inline, env, fallback) in [
            (
                &id_entry,
                &oauth.client_id,
                &oauth.client_id_env,
                builtin.as_ref().map(|c| c.client_id),
            ),
            (
                &secret_entry,
                &oauth.client_secret,
                &oauth.client_secret_env,
                builtin.as_ref().map(|c| c.client_secret),
            ),
        ] {
            let Some((ref setup_name, optional)) = *entry else {
                continue;
            };
            if optional {
                continue;
            }
            let resolved = self
                .resolve_oauth_credential(OAuthCredentialSources {
                    setup_secret_name: Some(setup_name),
                    inline_value: inline,
                    env_var_name: env,
                    builtin_value: fallback,
                })
                .await
                .is_some();
            if !resolved {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Which OAuth client entry a lower-cased name addresses, if any.
///
/// `Some(true)` is `client_id`, `Some(false)` is `client_secret`.
fn oauth_entry_kind(lower: &str) -> Option<bool> {
    if lower.ends_with("client_id") {
        Some(true)
    } else if lower.ends_with("client_secret") {
        Some(false)
    } else {
        None
    }
}
