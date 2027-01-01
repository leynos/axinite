//! Setup wizard schema for WASM channel capabilities files.
//!
//! Declares the secrets a channel requires during setup, optional
//! validation endpoints, and auto-generation settings.

use serde::{Deserialize, Serialize};

/// Setup configuration schema.
///
/// Allows channels to declare their setup requirements for the wizard.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SetupSchema {
    /// Required secrets that must be configured during setup.
    #[serde(default)]
    pub required_secrets: Vec<SecretSetupSchema>,

    /// Optional validation endpoint to verify configuration.
    /// Placeholders like {secret_name} are replaced with actual values.
    #[serde(default)]
    pub validation_endpoint: Option<String>,

    /// User-facing URL where they can create/manage credentials.
    #[serde(default)]
    pub setup_url: Option<String>,
}

/// Configuration for a secret required during setup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretSetupSchema {
    /// Secret name in the secrets store (e.g., "telegram_bot_token").
    pub name: String,

    /// Prompt to show the user during setup.
    pub prompt: String,

    /// Optional regex for validation.
    #[serde(default)]
    pub validation: Option<String>,

    /// Whether this secret is optional.
    #[serde(default)]
    pub optional: bool,

    /// Auto-generate configuration if the user doesn't provide a value.
    #[serde(default)]
    pub auto_generate: Option<AutoGenerateSchema>,
}

/// Upper bound on a manifest-declared generated-secret length.
///
/// `AutoGenerateSchema::length` is a bare `usize`, so without a bound a
/// manifest could ask for an allocation that aborts the process. Both setup
/// entry points check this constant: the manager's auto-generation and the
/// CLI channel wizard. A length of zero is also rejected, because it would
/// store an empty secret that satisfies no provider.
pub const MAX_AUTO_GENERATE_SECRET_BYTES: usize = 1024;

/// Configuration for auto-generating a secret value.
///
/// `length` is range-checked during deserialization, so a manifest that
/// declares an unusable length is rejected when it is parsed rather than
/// silently ignored at generation time. The setup paths keep their guards as
/// defence in depth, but a valid manifest never reaches them out of range.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoGenerateSchema {
    /// Length of the generated value in bytes (will be hex-encoded).
    #[serde(
        default = "default_auto_generate_length",
        deserialize_with = "deserialize_generated_length"
    )]
    pub length: usize,
}

fn default_auto_generate_length() -> usize {
    32
}

/// Reject a manifest-declared length outside the usable range.
fn deserialize_generated_length<'de, D>(deserializer: D) -> Result<usize, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    let length = usize::deserialize(deserializer)?;
    if !valid_generated_length(length) {
        return Err(D::Error::custom(format!(
            "auto_generate.length must be between 1 and {MAX_AUTO_GENERATE_SECRET_BYTES}, got {length}"
        )));
    }
    Ok(length)
}

/// Whether a manifest-declared generated-secret length is usable.
pub(crate) fn valid_generated_length(length: usize) -> bool {
    (1..=MAX_AUTO_GENERATE_SECRET_BYTES).contains(&length)
}
