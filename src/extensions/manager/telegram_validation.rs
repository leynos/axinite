//! Telegram bot-token validation used while saving channel setup secrets.

use crate::extensions::ExtensionError;

/// Check a Telegram bot token against the API; an empty token is accepted
/// unchecked.
///
/// The caller decides when this applies and passes the trimmed value, so a bad
/// token is caught both on first setup and on reconfigure, before the channel
/// activates and can show as active with a bad token.
pub(super) async fn validate_telegram_bot_token(token: &str) -> Result<(), ExtensionError> {
    if token.is_empty() {
        return Ok(());
    }
    let encoded_token = url::form_urlencoded::byte_serialize(token.as_bytes()).collect::<String>();
    let url = format!("https://api.telegram.org/bot{}/getMe", encoded_token);
    let resp = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| ExtensionError::Other(e.to_string()))?
        .get(&url)
        .send()
        .await
        .map_err(request_error)?;
    if !resp.status().is_success() {
        return Err(invalid_status_error(resp.status()));
    }
    Ok(())
}

/// Reject a non-success response without quoting the token or request URL.
fn invalid_status_error(status: reqwest::StatusCode) -> ExtensionError {
    ExtensionError::Other(format!(
        "Invalid bot token (Telegram API returned {status})"
    ))
}

/// Format a failed request without the URL that embeds the token.
fn request_error(error: reqwest::Error) -> ExtensionError {
    ExtensionError::Other(format!(
        "Failed to validate bot token: {}",
        error.without_url()
    ))
}

#[cfg(test)]
mod tests {
    //! Error-formatting tests for the token-bearing request URL.

    use super::{invalid_status_error, request_error};

    #[test]
    fn an_invalid_token_error_carries_only_the_status() {
        let sentinel = "123456:AA-sentinel-token";
        let formatted = invalid_status_error(reqwest::StatusCode::UNAUTHORIZED).to_string();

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
