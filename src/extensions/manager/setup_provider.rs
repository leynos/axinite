//! Provider credential checks that run before any setup write.
//!
//! A rejected credential must never replace a working one, so these checks run
//! against the planned values before the first effect executes.

use crate::extensions::setup::SetupOperation;

/// Credential name Telegram validates against its API.
const TELEGRAM_TOKEN_FIELD: &str = "telegram_bot_token";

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
