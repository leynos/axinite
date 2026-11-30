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
        // The request URL embeds the token; strip it before the error is
        // formatted or logged.
        .map_err(|e| {
            ExtensionError::Other(format!("Failed to validate bot token: {}", e.without_url()))
        })?;
    if !resp.status().is_success() {
        return Err(ExtensionError::Other(format!(
            "Invalid bot token (Telegram API returned {})",
            resp.status()
        )));
    }
    Ok(())
}
