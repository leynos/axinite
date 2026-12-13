//! Required credentials are judged by their live state, not mere presence.
//!
//! An expired row still exists in the store, so a presence-only read would
//! report a tool as ready while its credential can no longer authenticate.

use super::setup_fixture::build_fixture;
use crate::extensions::ToolAuthState;
use crate::secrets::CreateSecretParams;

/// A tool whose only setup obligation is one required credential.
const REQUIRED_SECRET_MANIFEST: &str = r#"{
  "setup": {
    "fields": [
      {"type": "secret", "name": "api_key", "prompt": "API key"}
    ]
  }
}"#;

/// A stored credential counts only while it has not expired.
#[tokio::test]
async fn required_credentials_are_judged_by_live_state() {
    // Absent: the tool needs setup.
    let absent = build_fixture("jmap", REQUIRED_SECRET_MANIFEST);
    assert_eq!(
        absent
            .manager
            .check_tool_auth_status("jmap")
            .await
            .expect("auth status"),
        ToolAuthState::NeedsSetup
    );
    assert!(
        !absent
            .manager
            .setup_readiness("jmap")
            .await
            .expect("readiness")
    );

    // Expired: the row exists but must not satisfy the requirement.
    let expired = build_fixture("jmap", REQUIRED_SECRET_MANIFEST);
    let past = chrono::Utc::now() - chrono::Duration::hours(1);
    expired
        .secrets
        .create(
            "test",
            CreateSecretParams::new("api_key", "old-value").with_expiry(past),
        )
        .await
        .expect("store an expired credential");
    assert_eq!(
        expired
            .manager
            .check_tool_auth_status("jmap")
            .await
            .expect("auth status"),
        ToolAuthState::NeedsSetup
    );
    assert!(
        !expired
            .manager
            .setup_readiness("jmap")
            .await
            .expect("readiness")
    );

    // Live: the same declaration is satisfied.
    let live = build_fixture("jmap", REQUIRED_SECRET_MANIFEST);
    let future = chrono::Utc::now() + chrono::Duration::hours(1);
    live.secrets
        .create(
            "test",
            CreateSecretParams::new("api_key", "fresh-value").with_expiry(future),
        )
        .await
        .expect("store a live credential");
    assert_eq!(
        live.manager
            .check_tool_auth_status("jmap")
            .await
            .expect("auth status"),
        ToolAuthState::Ready
    );
    assert!(
        live.manager
            .setup_readiness("jmap")
            .await
            .expect("readiness")
    );
}
