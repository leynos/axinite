//! OAuth-readiness tests split from the token readiness suite.

use super::setup_fixture::build_fixture;
use crate::extensions::ToolAuthState;
use crate::secrets::CreateSecretParams;

/// A stored OAuth token counts only while it is live.
#[tokio::test]
async fn oauth_readiness_follows_token_liveness() {
    const OAUTH_ONLY_MANIFEST: &str = r#"{
      "auth": {
        "secret_name": "api_token",
        "oauth": {
          "authorization_url": "https://example.com/authorize",
          "token_url": "https://example.com/token"
        }
      }
    }"#;
    let expired = build_fixture("jmap", OAUTH_ONLY_MANIFEST);
    let past = chrono::Utc::now() - chrono::Duration::hours(1);
    expired
        .secrets
        .create(
            "test",
            CreateSecretParams::new("api_token", "old").with_expiry(past),
        )
        .await
        .expect("store an expired token");
    assert_eq!(
        expired
            .manager
            .check_tool_auth_status("jmap")
            .await
            .expect("auth status"),
        ToolAuthState::NeedsAuth,
        "an expired token is not readiness"
    );

    let live = build_fixture("jmap", OAUTH_ONLY_MANIFEST);
    let future = chrono::Utc::now() + chrono::Duration::hours(1);
    live.secrets
        .create(
            "test",
            CreateSecretParams::new("api_token", "new").with_expiry(future),
        )
        .await
        .expect("store a live token");
    assert_eq!(
        live.manager
            .check_tool_auth_status("jmap")
            .await
            .expect("auth status"),
        ToolAuthState::Ready
    );

    let absent = build_fixture("jmap", OAUTH_ONLY_MANIFEST);
    assert_eq!(
        absent
            .manager
            .check_tool_auth_status("jmap")
            .await
            .expect("auth status"),
        ToolAuthState::NeedsAuth
    );
}

/// Non-OAuth tools must provide their declared client credentials.
#[tokio::test]
async fn a_non_oauth_tool_requires_client_credentials() {
    const API_KEY_MANIFEST: &str = r#"{
      "auth": {
        "secret_name": "api_token",
        "display_name": "Example"
      },
      "setup": {
        "fields": [
          {"type": "secret", "name": "client_secret", "prompt": "Client secret"}
        ]
      }
    }"#;
    let fixture = build_fixture("jmap", API_KEY_MANIFEST);
    fixture
        .secrets
        .create("test", CreateSecretParams::new("api_token", "token-value"))
        .await
        .expect("store the token");

    assert_eq!(
        fixture
            .manager
            .check_tool_auth_status("jmap")
            .await
            .expect("auth status"),
        ToolAuthState::NeedsSetup,
        "without OAuth the client secret remains a setup obligation"
    );
}
