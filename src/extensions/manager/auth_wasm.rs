//! WASM tool auth: capabilities, OAuth scopes, and credential resolution.

use crate::extensions::{AuthResult, ExtensionError, ExtensionKind};
use crate::secrets::CreateSecretParams;
use crate::tools::wasm::discover_tools;

use super::ExtensionManager;

/// Candidate sources for a single OAuth credential, tried in priority order:
/// secrets store → inline → env var → builtin default.
pub(super) struct OAuthCredentialSources<'a> {
    /// Setup-tab secret name to look up in the secrets store first.
    pub setup_secret_name: Option<&'a str>,
    /// Inline value from `capabilities.json`.
    pub inline_value: &'a Option<String>,
    /// Runtime environment variable name.
    pub env_var_name: &'a Option<String>,
    /// Built-in default value.
    pub builtin_value: Option<&'a str>,
}

/// Value of the tool's configured env var, when one is declared and set.
fn env_var_token(
    env_context: &crate::config::EnvContext,
    auth: &crate::tools::wasm::AuthCapabilitySchema,
) -> Option<String> {
    let env_var = auth.env_var.as_ref()?;
    env_context.get(env_var).map(str::to_string)
}

/// Instructions for manual token entry when a tool has no OAuth config.
fn manual_token_prompt(name: &str, auth: crate::tools::wasm::AuthCapabilitySchema) -> AuthResult {
    let display = auth.display_name.unwrap_or_else(|| name.to_string());
    let instructions = auth
        .instructions
        .unwrap_or_else(|| format!("Please provide your {} API token/key.", display));

    AuthResult::awaiting_token(name, ExtensionKind::WasmTool, instructions, auth.setup_url)
}

impl ExtensionManager {
    /// Read a WASM tool's auth configuration from its capabilities file.
    ///
    /// Returns `None` when the tool has no capabilities file or declares no
    /// auth section; read and parse failures are propagated.
    async fn load_tool_auth(
        &self,
        name: &str,
    ) -> Result<Option<crate::tools::wasm::AuthCapabilitySchema>, ExtensionError> {
        let cap_path = self
            .wasm_tools_dir
            .join(format!("{}.capabilities.json", name));

        if !cap_path.exists() {
            return Ok(None);
        }

        let cap_bytes = tokio::fs::read(&cap_path)
            .await
            .map_err(|e| ExtensionError::Other(e.to_string()))?;

        let cap_file = crate::tools::wasm::CapabilitiesFile::from_bytes(&cap_bytes)
            .map_err(|e| ExtensionError::Other(e.to_string()))?;

        Ok(cap_file.auth)
    }

    /// Store a credential value for the tool's secret name.
    async fn store_tool_secret(
        &self,
        name: &str,
        secret_name: &str,
        value: &str,
    ) -> Result<(), ExtensionError> {
        let params = CreateSecretParams::new(secret_name, value).with_provider(name.to_string());
        self.secrets
            .create(&self.user_id, params)
            .await
            .map(|_| ())
            .map_err(|e| ExtensionError::AuthFailed(e.to_string()))
    }

    /// Whether a stored token exists and still covers all required OAuth
    /// scopes (scope expansion forces re-auth).
    async fn tool_token_valid(
        &self,
        name: &str,
        auth: &crate::tools::wasm::AuthCapabilitySchema,
    ) -> Result<bool, ExtensionError> {
        // A store read failure is not "no token": authentication must not
        // start a fresh flow from an unreadable backend.
        let token_exists = match self.secrets.exists(&self.user_id, &auth.secret_name).await {
            Ok(exists) => exists,
            Err(error) => {
                tracing::warn!(
                    tool = name,
                    error = %error,
                    "Failed to read the stored credential"
                );
                return Err(ExtensionError::Other(
                    "credential storage is unavailable".to_string(),
                ));
            }
        };
        if !token_exists {
            return Ok(false);
        }

        // If this tool has OAuth config, check whether new scopes are needed
        let Some(ref oauth) = auth.oauth else {
            return Ok(true);
        };
        // A pending purge makes the stored token stale even before the purge
        // runs, so authentication must start a fresh flow.
        if self.oauth_purge_pending(name).await? {
            return Ok(false);
        }
        let merged = self
            .collect_shared_scopes(&auth.secret_name, &oauth.scopes)
            .await;
        let needs = self
            .needs_scope_expansion(&auth.secret_name, &merged)
            .await?;
        tracing::debug!(
            tool = name,
            secret_name = %auth.secret_name,
            merged_scopes = ?merged,
            needs_reauth = needs,
            "Scope expansion check"
        );
        Ok(!needs)
    }

    /// Start the browser-based OAuth flow, or report that client credentials
    /// must be configured in the Setup tab first.
    async fn oauth_or_needs_setup(
        &self,
        name: &str,
        auth: &crate::tools::wasm::AuthCapabilitySchema,
        oauth: &crate::tools::wasm::OAuthConfigSchema,
    ) -> Result<AuthResult, ExtensionError> {
        if self.needs_setup_credentials(name, auth, oauth).await? {
            let display = auth.display_name.as_deref().unwrap_or(name);
            return Ok(AuthResult::needs_setup(
                name,
                ExtensionKind::WasmTool,
                format!(
                    "Configure OAuth credentials for {} in the Setup tab.",
                    display
                ),
                auth.setup_url.clone(),
            ));
        }

        self.start_wasm_oauth(name, auth, oauth)
            .await
            .map_err(|e| ExtensionError::AuthFailed(e.to_string()))
    }

    pub(super) async fn auth_wasm_tool(
        &self,
        name: &str,
        token: Option<&str>,
    ) -> Result<AuthResult, ExtensionError> {
        let Some(auth) = self.load_tool_auth(name).await? else {
            return Ok(AuthResult::no_auth_required(name, ExtensionKind::WasmTool));
        };

        // A pending purge belongs to the previous credential. Remove that
        // grant and its marker before storing or authorizing a new one.
        if auth.oauth.is_some() {
            self.reconcile_grant_before_authorization(name)
                .await
                .map_err(|error| ExtensionError::AuthFailed(error.to_string()))?;
        }

        // Check env var first: store its value as a secret
        if let Some(value) = env_var_token(&self.env_context, &auth) {
            self.store_tool_secret(name, &auth.secret_name, &value)
                .await?;
            return Ok(AuthResult::authenticated(name, ExtensionKind::WasmTool));
        }

        // Check if already authenticated (with scope expansion detection);
        // an expired scope set falls through to the OAuth branch below.
        if self.tool_token_valid(name, &auth).await? {
            return Ok(AuthResult::authenticated(name, ExtensionKind::WasmTool));
        }

        // If a token was provided, store it
        if let Some(token_value) = token {
            self.store_tool_secret(name, &auth.secret_name, token_value)
                .await?;
            return Ok(AuthResult::authenticated(name, ExtensionKind::WasmTool));
        }

        // OAuth flow: if the tool has OAuth config, start the browser-based flow.
        // But only if credentials are available — if the tool has setup secrets
        // for client_id/secret that aren't configured yet, return needs_setup.
        if let Some(ref oauth) = auth.oauth {
            return self.oauth_or_needs_setup(name, &auth, oauth).await;
        }

        // Return instructions for manual token entry
        Ok(manual_token_prompt(name, auth))
    }

    /// Load and parse a WASM tool's capabilities file.
    ///
    /// Returns `None` if the file doesn't exist or can't be parsed.
    pub(super) async fn load_tool_capabilities(
        &self,
        name: &str,
    ) -> Option<crate::tools::wasm::CapabilitiesFile> {
        self.read_tool_capabilities(name).await.ok().flatten()
    }

    /// Read a WASM tool's capabilities file, distinguishing absence from
    /// unreadable or invalid content.
    pub(super) async fn read_tool_capabilities(
        &self,
        name: &str,
    ) -> Result<Option<crate::tools::wasm::CapabilitiesFile>, ExtensionError> {
        let cap_path = self
            .wasm_tools_dir
            .join(format!("{}.capabilities.json", name));
        match tokio::fs::read(&cap_path).await {
            Ok(bytes) => crate::tools::wasm::CapabilitiesFile::from_bytes(&bytes)
                .map(Some)
                .map_err(|error| {
                    ExtensionError::Other(format!(
                        "invalid capabilities file for '{name}': {error}"
                    ))
                }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(ExtensionError::Other(format!(
                "failed to read capabilities file for '{name}': {error}"
            ))),
        }
    }

    /// Collect merged OAuth scopes from all installed tools sharing the same secret_name.
    ///
    /// When multiple tools share an OAuth provider (e.g., google-calendar and google-drive
    /// both use `google_oauth_token`), we request all their scopes in a single OAuth flow
    /// so one login covers everything.
    pub(super) async fn collect_shared_scopes(
        &self,
        secret_name: &str,
        base_scopes: &[String],
    ) -> Vec<String> {
        let mut all_scopes: std::collections::BTreeSet<String> =
            base_scopes.iter().cloned().collect();

        if let Ok(tools) = discover_tools(&self.wasm_tools_dir).await {
            for tool_name in tools.keys() {
                if let Some(scopes) = self.oauth_scopes_for_secret(tool_name, secret_name).await {
                    all_scopes.extend(scopes);
                }
            }
        }

        all_scopes.into_iter().collect()
    }

    /// OAuth scopes declared by `tool_name` when its auth shares `secret_name`.
    ///
    /// Returns `None` when the tool has no capabilities file, declares no
    /// auth, uses a different secret, or has no OAuth configuration.
    pub(super) async fn oauth_scopes_for_secret(
        &self,
        tool_name: &str,
        secret_name: &str,
    ) -> Option<Vec<String>> {
        let cap = self.load_tool_capabilities(tool_name).await?;
        let auth = cap.auth.as_ref()?;
        if auth.secret_name != secret_name {
            return None;
        }
        let oauth = auth.oauth.as_ref()?;
        Some(oauth.scopes.clone())
    }

    /// Check whether the stored scopes are insufficient for the merged scopes.
    ///
    /// A missing or expired scope record means a legacy token, so re-auth is
    /// required. Any other store failure is an error: an unreadable backend
    /// must not be reported as a scope expansion.
    pub(super) async fn needs_scope_expansion(
        &self,
        secret_name: &str,
        merged_scopes: &[String],
    ) -> Result<bool, ExtensionError> {
        if merged_scopes.is_empty() {
            return Ok(false);
        }

        let scopes_key = format!("{}_scopes", secret_name);
        let stored_scopes: std::collections::HashSet<String> =
            match self.secrets.get_decrypted(&self.user_id, &scopes_key).await {
                Ok(secret) => {
                    let scopes: std::collections::HashSet<String> = secret
                        .expose()
                        .split_whitespace()
                        .map(String::from)
                        .collect();
                    tracing::debug!(
                        secret_name,
                        stored_scopes = ?scopes,
                        "Loaded stored scopes for expansion check"
                    );
                    scopes
                }
                Err(
                    crate::secrets::SecretError::NotFound(_) | crate::secrets::SecretError::Expired,
                ) => {
                    // No stored scopes record — this is a legacy token created before
                    // scope tracking. Force re-auth to ensure all required scopes are granted.
                    tracing::debug!(
                        secret_name,
                        "No stored scopes record, forcing re-auth for legacy token"
                    );
                    return Ok(true);
                }
                Err(error) => {
                    tracing::warn!(
                        secret_name,
                        error = %error,
                        "Failed to read stored scopes for expansion check"
                    );
                    return Err(ExtensionError::Other(
                        "credential storage is unavailable".to_string(),
                    ));
                }
            };

        // Check if any merged scope is missing from stored scopes
        Ok(merged_scopes
            .iter()
            .any(|scope| !stored_scopes.contains(scope)))
    }

    /// Resolve an OAuth credential value via: secrets store → inline → env var → builtin.
    ///
    /// For web gateway users, the secrets store is checked first because client_id/secret
    /// may have been entered via the Setup tab (stored as setup secrets).
    pub(super) async fn resolve_oauth_credential(
        &self,
        sources: OAuthCredentialSources<'_>,
    ) -> Option<String> {
        // 1. Check secrets store (entered via Setup tab)
        if let Some(secret_name) = sources.setup_secret_name
            && let Ok(secret) = self.secrets.get_decrypted(&self.user_id, secret_name).await
        {
            let val = secret.expose();
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }

        // 2. Inline value from capabilities.json
        if let Some(val) = sources.inline_value {
            return Some(val.clone());
        }

        // 3. Runtime environment variable from the startup snapshot
        if let Some(env) = sources.env_var_name
            && let Some(val) = self.env_context.get(env)
        {
            return Some(val.to_string());
        }

        // 4. Built-in defaults
        sources.builtin_value.map(String::from)
    }
}
