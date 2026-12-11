//! Root capabilities-file schema: parsing, nested-wrapper resolution,
//! validation warnings, and conversion to runtime [`Capabilities`].

use serde::{Deserialize, Serialize};

use crate::tools::wasm::{
    Capabilities, SecretsCapability, ToolInvokeCapability, WorkspaceCapability,
};

use super::auth::{AuthCapabilitySchema, ToolSetupFieldSchema, ToolSetupSchema};
use super::http::HttpCapabilitySchema;
use super::sections::{
    SecretsCapabilitySchema, ToolInvokeCapabilitySchema, WorkspaceCapabilitySchema,
};

/// Root schema for a capabilities JSON file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CapabilitiesFile {
    /// Extension version (semver).
    #[serde(default)]
    pub version: Option<String>,

    /// WIT interface version this extension was compiled against (semver).
    #[serde(default)]
    pub wit_version: Option<String>,

    /// HTTP request capability.
    #[serde(default)]
    pub http: Option<HttpCapabilitySchema>,

    /// Secret existence checks.
    #[serde(default)]
    pub secrets: Option<SecretsCapabilitySchema>,

    /// Tool invocation via aliases.
    #[serde(default)]
    pub tool_invoke: Option<ToolInvokeCapabilitySchema>,

    /// Workspace file read access.
    #[serde(default)]
    pub workspace: Option<WorkspaceCapabilitySchema>,

    /// Authentication setup instructions.
    /// Used by `axinite config` to guide users through auth setup.
    #[serde(default)]
    pub auth: Option<AuthCapabilitySchema>,

    /// Setup schema: secrets the user must provide before the tool can be used.
    /// Mirrors the channel `setup.required_secrets` pattern.
    #[serde(default)]
    pub setup: Option<ToolSetupSchema>,

    /// Nested capabilities wrapper for channel-level JSON compatibility.
    ///
    /// Channel capabilities files nest tool capabilities under a `"capabilities"` key.
    /// This allows `from_json()`/`from_bytes()` to also parse channel-level JSON;
    /// inner fields are promoted into top-level fields by `resolve_nested()`.
    /// Always `None` after construction via the public parse methods.
    #[serde(default, skip_serializing)]
    pub capabilities: Option<Box<CapabilitiesFile>>,
}

impl CapabilitiesFile {
    /// Parse from JSON string.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str::<Self>(json).map(Self::resolve_nested)
    }

    /// Parse from JSON bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice::<Self>(bytes).map(Self::resolve_nested)
    }

    /// Merge nested `capabilities` wrapper into top-level fields.
    ///
    /// Channel-level JSON nests tool capabilities under `"capabilities"`.
    /// This promotes the inner fields so callers can access them uniformly.
    fn resolve_nested(mut self) -> Self {
        if let Some(inner) = self.capabilities.take() {
            let inner = inner.resolve_nested();
            self.http = self.http.or(inner.http);
            self.secrets = self.secrets.or(inner.secrets);
            self.tool_invoke = self.tool_invoke.or(inner.tool_invoke);
            self.workspace = self.workspace.or(inner.workspace);
            self.auth = self.auth.or(inner.auth);
            self.setup = self.setup.or(inner.setup);
        }
        self
    }

    /// Validate the capabilities file and emit warnings for common misconfigurations.
    ///
    /// Called once at load time to catch issues early. Warnings are emitted via
    /// `tracing::warn` so they show up in startup logs without blocking loading.
    pub fn validate(&self, name: &str) {
        if let Some(setup) = &self.setup {
            self.warn_setup_without_auth(setup, name);
            warn_short_secret_prompts(setup, name);
        }
        if let Some(auth) = &self.auth {
            warn_manual_auth_gaps(auth, name);
        }
    }

    /// Warn when required secrets are declared without an `auth` section,
    /// which prevents the chat-based auth card from displaying.
    fn warn_setup_without_auth(&self, setup: &ToolSetupSchema, name: &str) {
        if self.auth.is_some() {
            return;
        }
        // Typed `fields` are setup declarations too, so a typed-only tool
        // needs the same auth-card warning.
        let has_legacy = !setup.required_secrets.is_empty();
        let has_typed = !setup.fields.is_empty();
        if !has_legacy && !has_typed {
            return;
        }
        tracing::warn!(
            tool = name,
            "setup.required_secrets defined but no 'auth' section — \
             chat-based auth card will not display for this tool"
        );
    }

    /// Convert to runtime Capabilities.
    pub fn to_capabilities(&self) -> Capabilities {
        let mut caps = Capabilities::default();

        if let Some(http) = &self.http {
            caps.http = Some(http.to_http_capability());
        }

        if let Some(secrets) = &self.secrets {
            caps.secrets = Some(SecretsCapability {
                allowed_names: secrets.allowed_names.clone(),
            });
        }

        if let Some(tool_invoke) = &self.tool_invoke {
            caps.tool_invoke = Some(ToolInvokeCapability {
                aliases: tool_invoke.aliases.clone(),
                rate_limit: tool_invoke
                    .rate_limit
                    .as_ref()
                    .map(|r| r.to_rate_limit_config())
                    .unwrap_or_default(),
            });
        }

        if let Some(workspace) = &self.workspace {
            caps.workspace_read = Some(WorkspaceCapability {
                allowed_prefixes: workspace.allowed_prefixes.clone(),
                reader: None, // Injected at runtime
            });
        }

        caps
    }
}

/// Warn about required-secret prompts too short to guide the user.
fn warn_short_secret_prompts(setup: &ToolSetupSchema, name: &str) {
    const MIN_PROMPT_LENGTH: usize = 30;

    let legacy = setup
        .required_secrets
        .iter()
        .map(|secret| (&secret.name, &secret.prompt));
    let typed = setup.fields.iter().filter_map(|field| match field {
        ToolSetupFieldSchema::Secret { name, prompt, .. } => Some((name, prompt)),
        ToolSetupFieldSchema::Endpoint { .. } => None,
    });
    for (secret, prompt) in legacy.chain(typed) {
        if prompt.len() >= MIN_PROMPT_LENGTH {
            continue;
        }
        tracing::warn!(
            tool = name,
            secret = secret.as_str(),
            prompt = prompt.as_str(),
            "setup prompt is shorter than {} chars — consider a more descriptive \
             prompt that tells the user where to find this value",
            MIN_PROMPT_LENGTH
        );
    }
}

/// Warn when a manual (non-OAuth) auth section lacks a setup link or
/// instructions, leaving the user with no way to obtain credentials.
fn warn_manual_auth_gaps(auth: &AuthCapabilitySchema, name: &str) {
    if auth.oauth.is_some() {
        return;
    }
    if auth.setup_url.is_none() {
        tracing::warn!(
            tool = name,
            "auth section has no OAuth and no setup_url — \
             user has no link to obtain credentials"
        );
    }
    if auth.instructions.is_none() {
        tracing::warn!(
            tool = name,
            "auth section has no OAuth and no instructions — \
             user has no guidance on how to obtain credentials"
        );
    }
}
