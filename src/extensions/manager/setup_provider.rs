//! Provider credential checks that run before any setup write.
//!
//! A rejected credential must never replace a working one, so these checks run
//! against the planned values before the first effect executes.

use crate::extensions::ExtensionError;
use crate::extensions::setup::{PlannedEffect, SetupOperation};

use super::telegram_validation::TelegramTokenError;

/// Credential name Telegram validates against its API.
const TELEGRAM_TOKEN_FIELD: &str = "telegram_bot_token";

/// Validate submitted provider credentials before any write.
///
/// Providers are selected by the declared field, not by the extension's
/// literal name, so a renamed extension keeps the same check.
pub(super) async fn validate_provider_credentials(
    effects: &[PlannedEffect],
) -> Result<(), ExtensionError> {
    for effect in effects {
        let PlannedEffect::WriteSecret { name, value } = effect else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if name.as_str() == TELEGRAM_TOKEN_FIELD {
            super::telegram_validation::validate_telegram_bot_token(value)
                .await
                .map_err(provider_error)?;
        }
    }
    Ok(())
}

/// Map a failed token check to a value-free rejection or a generic failure.
fn provider_error(error: TelegramTokenError) -> ExtensionError {
    match error {
        TelegramTokenError::Rejected(status) => {
            tracing::warn!(
                field = TELEGRAM_TOKEN_FIELD,
                status = status.as_u16(),
                "Telegram rejected the bot token"
            );
            ExtensionError::SetupRejected {
                category: "telegram_token_rejected",
                field: Some(TELEGRAM_TOKEN_FIELD.to_string()),
            }
        }
        TelegramTokenError::Unavailable(detail) => ExtensionError::Other(detail),
    }
}

/// Trim a submitted Telegram bot token before planning.
///
/// Validation trims the token before calling the provider, so the stored
/// value must be the same trimmed value; otherwise a token with surrounding
/// whitespace validates and then fails when the channel uses it.
pub(super) fn normalize_submitted_token(operations: &mut [SetupOperation]) {
    for operation in operations {
        if let SetupOperation::Secret { name, value } = operation
            && name.as_str() == TELEGRAM_TOKEN_FIELD
        {
            *value = value.trim().to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    //! Provider token normalization tests.

    use super::{normalize_submitted_token, provider_error};
    use crate::extensions::ExtensionError;
    use crate::extensions::manager::telegram_validation::TelegramTokenError;
    use crate::extensions::setup::{CredentialName, SetupOperation};

    #[test]
    fn a_rejected_token_becomes_a_stable_setup_rejection() {
        let error = provider_error(TelegramTokenError::Rejected(
            reqwest::StatusCode::UNAUTHORIZED,
        ));

        assert!(matches!(
            error,
            ExtensionError::SetupRejected { category, field }
                if category == "telegram_token_rejected"
                    && field.as_deref() == Some("telegram_bot_token")
        ));
    }

    #[test]
    fn an_unavailable_check_stays_a_generic_failure() {
        let error = provider_error(TelegramTokenError::Unavailable(
            "connection refused".to_string(),
        ));

        assert!(matches!(
            error,
            ExtensionError::Other(message) if message.contains("connection refused")
        ));
    }

    fn token(value: &str) -> SetupOperation {
        SetupOperation::Secret {
            name: CredentialName::parse("telegram_bot_token").expect("valid"),
            value: value.to_string(),
        }
    }

    #[test]
    fn a_telegram_token_is_trimmed_before_planning() {
        let mut operations = vec![token("  abc123  ")];
        normalize_submitted_token(&mut operations);
        assert!(matches!(
            &operations[0],
            SetupOperation::Secret { value, .. } if value == "abc123"
        ));
    }

    #[test]
    fn another_field_keeps_its_submitted_value() {
        let mut operations = vec![SetupOperation::Secret {
            name: CredentialName::parse("other_token").expect("valid"),
            value: "  abc123  ".to_string(),
        }];
        normalize_submitted_token(&mut operations);
        assert!(matches!(
            &operations[0],
            SetupOperation::Secret { value, .. } if value == "  abc123  "
        ));
    }
}
