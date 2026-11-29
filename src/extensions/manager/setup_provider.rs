//! Provider credential checks that run before any setup write.
//!
//! A rejected credential must never replace a working one, so these checks run
//! against the planned values before the first effect executes.

use crate::extensions::ExtensionError;
use crate::extensions::setup::{PlannedEffect, SetupOperation};

use super::ExtensionManager;

/// Credential name Telegram validates against its API.
const TELEGRAM_TOKEN_FIELD: &str = "telegram_bot_token";

impl ExtensionManager {
    /// Validate a submitted provider credential before any write.
    pub(super) async fn validate_provider_credentials(
        &self,
        name: &str,
        effects: &[PlannedEffect],
    ) -> Result<(), ExtensionError> {
        if name != "telegram" {
            return Ok(());
        }
        let Some(token) = submitted_token(effects) else {
            return Ok(());
        };
        let token = token.trim();
        if token.is_empty() {
            return Ok(());
        }
        super::telegram_validation::validate_telegram_bot_token(token).await
    }
}

/// Trim a submitted Telegram bot token before planning.
///
/// Validation trims the token before calling the provider, so the stored
/// value must be the same trimmed value; otherwise a token with surrounding
/// whitespace validates and then fails when the channel uses it.
pub(super) fn normalize_submitted_token(name: &str, operations: &mut [SetupOperation]) {
    if name != "telegram" {
        return;
    }
    for operation in operations {
        if let SetupOperation::Secret { name, value } = operation
            && name.as_str() == TELEGRAM_TOKEN_FIELD
        {
            *value = value.trim().to_string();
        }
    }
}

/// The planned token value, when the submission replaces it.
fn submitted_token(effects: &[PlannedEffect]) -> Option<&str> {
    effects.iter().find_map(|effect| match effect {
        PlannedEffect::WriteSecret { name, value } if name.as_str() == TELEGRAM_TOKEN_FIELD => {
            Some(value.as_str())
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    //! Provider token normalization tests.

    use super::normalize_submitted_token;
    use crate::extensions::setup::{CredentialName, SetupOperation};

    fn token(value: &str) -> SetupOperation {
        SetupOperation::Secret {
            name: CredentialName::parse("telegram_bot_token").expect("valid"),
            value: value.to_string(),
        }
    }

    #[test]
    fn a_telegram_token_is_trimmed_before_planning() {
        let mut operations = vec![token("  abc123  ")];
        normalize_submitted_token("telegram", &mut operations);
        assert!(matches!(
            &operations[0],
            SetupOperation::Secret { value, .. } if value == "abc123"
        ));
    }

    #[test]
    fn other_extensions_keep_their_submitted_value() {
        let mut operations = vec![token("  abc123  ")];
        normalize_submitted_token("jmap", &mut operations);
        assert!(matches!(
            &operations[0],
            SetupOperation::Secret { value, .. } if value == "  abc123  "
        ));
    }
}
