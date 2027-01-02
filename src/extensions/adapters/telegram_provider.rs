//! Telegram bot-token validation used while saving channel setup secrets.

use std::fmt;

use crate::extensions::setup::{
    PlannedEffect, ProviderValidationError, ProviderValidationFuture, SetupOperation,
    SetupProviderValidator, TOKEN_REJECTED_CATEGORY,
};

/// Why a Telegram token check failed.
///
/// The distinction lets the setup contract report a rejected token as a
/// stable category while a network or provider failure stays a generic error.
#[derive(Debug)]
enum TelegramTokenError {
    /// Telegram answered and refused the token.
    Rejected(reqwest::StatusCode),
    /// The check could not complete or Telegram could not answer.
    Unavailable(String),
}

impl fmt::Display for TelegramTokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(status) => write!(f, "Telegram rejected the bot token ({status})"),
            Self::Unavailable(detail) => write!(f, "Failed to validate bot token: {detail}"),
        }
    }
}

impl std::error::Error for TelegramTokenError {}

/// Credential field Telegram validates against its API.
const TELEGRAM_TOKEN_FIELD: &str = "telegram_bot_token";

/// Extension name that owns the Telegram credential.
const TELEGRAM_EXTENSION: &str = "telegram";

/// Provider validator that checks Telegram bot tokens.
#[derive(Debug, Default)]
pub struct TelegramProviderValidator;

impl SetupProviderValidator for TelegramProviderValidator {
    fn normalize(&self, extension: &str, operations: &mut [SetupOperation]) {
        // Only the Telegram extension submits this provider's credential.
        if !extension.eq_ignore_ascii_case(TELEGRAM_EXTENSION) {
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

    fn validate<'a>(
        &'a self,
        extension: &'a str,
        effects: &'a [PlannedEffect],
    ) -> ProviderValidationFuture<'a> {
        Box::pin(async move {
            // Only the Telegram extension submits this provider's credential.
            if !extension.eq_ignore_ascii_case(TELEGRAM_EXTENSION) {
                return Ok(());
            }
            for effect in effects {
                let PlannedEffect::WriteSecret { name, value } = effect else {
                    continue;
                };
                if name.as_str() != TELEGRAM_TOKEN_FIELD {
                    continue;
                }
                let value = value.trim();
                if value.is_empty() {
                    continue;
                }
                validate_telegram_bot_token(value)
                    .await
                    .map_err(|error| match error {
                        TelegramTokenError::Rejected(_) => ProviderValidationError::Rejected {
                            category: TOKEN_REJECTED_CATEGORY,
                            field: TELEGRAM_TOKEN_FIELD.to_string(),
                        },
                        TelegramTokenError::Unavailable(detail) => {
                            ProviderValidationError::Unavailable(detail)
                        }
                    })?;
            }
            Ok(())
        })
    }
}

/// Check a Telegram bot token against the API; an empty token is accepted
/// unchecked.
///
/// The caller decides when this applies and passes the trimmed value, so a bad
/// token is caught both on first setup and on reconfigure, before the channel
/// activates and can show as active with a bad token.
async fn validate_telegram_bot_token(token: &str) -> Result<(), TelegramTokenError> {
    if token.is_empty() {
        return Ok(());
    }
    let encoded_token = url::form_urlencoded::byte_serialize(token.as_bytes()).collect::<String>();
    let url = format!("https://api.telegram.org/bot{}/getMe", encoded_token);
    let resp = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|error| TelegramTokenError::Unavailable(error.to_string()))?
        .get(&url)
        .send()
        .await
        .map_err(request_error)?;
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    Err(status_error(status))
}

/// Classify a failed response without quoting the token or request URL.
fn status_error(status: reqwest::StatusCode) -> TelegramTokenError {
    // A rate-limited check says nothing about the token itself.
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return TelegramTokenError::Unavailable(format!(
            "Telegram API rate limited the check ({status})"
        ));
    }
    if status.is_client_error() {
        return TelegramTokenError::Rejected(status);
    }
    TelegramTokenError::Unavailable(format!("Telegram API returned {status}"))
}

/// Format a failed request without the URL that embeds the token.
fn request_error(error: reqwest::Error) -> TelegramTokenError {
    TelegramTokenError::Unavailable(error.without_url().to_string())
}

#[cfg(test)]
mod tests {
    //! Error-formatting tests for the token-bearing request URL.

    use super::{TelegramTokenError, request_error, status_error};

    #[test]
    fn a_rate_limited_check_is_unavailable_not_rejected() {
        assert!(matches!(
            status_error(reqwest::StatusCode::TOO_MANY_REQUESTS),
            TelegramTokenError::Unavailable(_)
        ));
        assert!(matches!(
            status_error(reqwest::StatusCode::UNAUTHORIZED),
            TelegramTokenError::Rejected(_)
        ));
        assert!(matches!(
            status_error(reqwest::StatusCode::BAD_GATEWAY),
            TelegramTokenError::Unavailable(_)
        ));
    }

    #[test]
    fn a_rejected_token_names_only_the_status() {
        let sentinel = "123456:AA-sentinel-token";
        let formatted = TelegramTokenError::Rejected(reqwest::StatusCode::UNAUTHORIZED).to_string();

        assert!(
            !formatted.contains(sentinel),
            "the token must not be included"
        );
        assert!(
            !formatted.contains("api.telegram.org"),
            "the URL must not be included"
        );
        assert!(
            formatted.contains("401"),
            "the status stays available for diagnosis"
        );
    }

    #[tokio::test]
    async fn a_failed_request_error_omits_the_token_and_url() {
        let sentinel = "123456:AA-sentinel-token";
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_millis(500))
            .build()
            .expect("client");
        let error = client
            .get(format!("http://127.0.0.1:1/bot{sentinel}/getMe"))
            .send()
            .await
            .expect_err("connection refused");

        let formatted = request_error(error).to_string();

        assert!(
            !formatted.contains(sentinel),
            "the token must not be logged"
        );
        assert!(
            !formatted.contains("127.0.0.1"),
            "the URL must not be logged"
        );
    }
}

#[cfg(test)]
mod normalization_tests {
    //! Provider token normalization tests.

    use super::TelegramProviderValidator;
    use crate::extensions::setup::{CredentialName, SetupOperation, SetupProviderValidator};

    fn token(value: &str) -> SetupOperation {
        SetupOperation::Secret {
            name: CredentialName::parse("telegram_bot_token").expect("valid"),
            value: value.to_string(),
        }
    }

    #[test]
    fn a_telegram_token_is_trimmed_before_planning() {
        let mut operations = vec![token("  abc123  ")];
        TelegramProviderValidator.normalize("telegram", &mut operations);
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
        TelegramProviderValidator.normalize("telegram", &mut operations);
        assert!(matches!(
            &operations[0],
            SetupOperation::Secret { value, .. } if value == "  abc123  "
        ));
    }

    #[test]
    fn a_mixed_case_telegram_extension_is_trimmed() {
        let mut operations = vec![token("  abc123  ")];
        TelegramProviderValidator.normalize("Telegram", &mut operations);
        assert!(matches!(
            &operations[0],
            SetupOperation::Secret { value, .. } if value == "abc123"
        ));
    }

    #[test]
    fn another_extension_keeps_a_telegram_named_value() {
        // The field name alone does not make the value Telegram's: only the
        // owning extension may have it rewritten.
        let mut operations = vec![token("  abc123  ")];
        TelegramProviderValidator.normalize("demo", &mut operations);
        assert!(matches!(
            &operations[0],
            SetupOperation::Secret { value, .. } if value == "  abc123  "
        ));
    }
}
