//! The OAuth grant purge must not report success while its marker remains.
//!
//! A leftover marker makes a later endpoint-only submission purge again, so
//! the failure is reported and the user's retry clears it.

use std::sync::Arc;

use super::setup_failing_store::FailingSecretsStore;
use super::setup_fixture::{build_fixture_with, secret_op};
use crate::extensions::ToolAuthState;
use crate::secrets::{CreateSecretParams, NativeSecretsStore};

/// A tool with an OAuth grant and one declared credential.
const OAUTH_TOOL_MANIFEST: &str = r#"{
  "auth": {
    "secret_name": "api_token",
    "oauth": {
      "authorization_url": "https://example.com/authorize",
      "token_url": "https://example.com/token"
    }
  },
  "setup": {
    "fields": [
      {"type": "secret", "name": "token", "prompt": "API token"}
    ]
  }
}"#;

/// A marker that cannot be deleted is a reported, retryable failure.
#[tokio::test]
async fn a_marker_that_cannot_be_cleared_is_reported() {
    let fixture = build_fixture_with(
        "jmap",
        OAUTH_TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_marker_deletes())),
    );

    let application = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "s3cret")])
        .await
        .expect("the submission returns a reported result");

    assert!(!application.succeeded());
    assert!(
        !application.activated(),
        "a leftover purge marker blocks activation"
    );
    assert!(
        application
            .error()
            .unwrap_or_default()
            .contains("retry marker"),
        "the failure names the marker: {:?}",
        application.error()
    );
}

/// A write that fails still leaves the obligation recorded for the next start.
#[tokio::test]
async fn a_purge_obligation_survives_a_failed_write_and_a_restart() {
    let store = Arc::new(FailingSecretsStore::failing_writes_and_deletes());
    NativeSecretsStore::create_if_absent(
        &*store,
        "test",
        CreateSecretParams::new("api_token", "old-token"),
    )
    .await
    .expect("seed the old grant token");

    let fixture = build_fixture_with("jmap", OAUTH_TOOL_MANIFEST, Some(store.clone()));
    let application = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "new-secret")])
        .await
        .expect("the submission returns a reported result");
    assert!(!application.succeeded(), "the refused write is reported");
    assert!(
        fixture
            .manager
            .oauth_purge_pending("jmap")
            .await
            .expect("marker readable"),
        "the obligation is recorded before the failed write"
    );

    // A restart sees the same store: the stored token belongs to the replaced
    // credential, so authentication must start a fresh flow.
    let restarted = build_fixture_with("jmap", OAUTH_TOOL_MANIFEST, Some(store));
    assert_eq!(
        restarted
            .manager
            .check_tool_auth_status("jmap")
            .await
            .expect("auth status"),
        ToolAuthState::NeedsAuth
    );
}
