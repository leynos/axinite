//! The OAuth grant purge must not report success while its marker remains.
//!
//! A leftover marker makes a later endpoint-only submission purge again, so
//! the failure is reported and the user's retry clears it.

use std::sync::Arc;

use super::setup_failing_store::FailingSecretsStore;
use super::setup_fixture::{build_fixture, build_fixture_with, secret_op};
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

/// Re-authorizing removes the stale grant and marker before storing the new one.
#[tokio::test]
async fn authorizing_again_removes_the_stale_grant_and_marker() {
    let fixture = build_fixture("jmap", OAUTH_TOOL_MANIFEST);
    for name in ["api_token", "api_token_scopes", "api_token_refresh_token"] {
        fixture
            .secrets
            .create("test", CreateSecretParams::new(name, "old"))
            .await
            .expect("seed the stale grant");
    }
    fixture
        .manager
        .record_oauth_purge_pending("jmap")
        .await
        .expect("record the obligation");

    fixture
        .manager
        .reconcile_grant_before_authorization("jmap")
        .await
        .expect("reconcile before authorizing");

    assert!(
        !fixture
            .manager
            .oauth_purge_pending("jmap")
            .await
            .expect("marker readable"),
        "the stale obligation is cleared"
    );
    assert!(
        !fixture
            .secrets
            .exists("test", "api_token")
            .await
            .expect("store readable"),
        "the stale grant is removed before the new one is stored"
    );

    // A new authorization stores its token; a later submission must not purge it.
    fixture
        .secrets
        .create("test", CreateSecretParams::new("api_token", "new"))
        .await
        .expect("store the new grant");
    fixture
        .manager
        .apply_setup("jmap", Vec::new())
        .await
        .expect("an endpoint-only submission still reports");
    assert!(
        fixture
            .secrets
            .exists("test", "api_token")
            .await
            .expect("store readable"),
        "the newly authorized grant survives later submissions"
    );
}

/// A failed kind lookup stops the submission before any credential write.
#[tokio::test]
async fn a_kind_lookup_failure_blocks_the_credential_write() {
    let fixture = build_fixture("jmap", OAUTH_TOOL_MANIFEST);
    for directory in ["tools", "channels"] {
        ambient_fs::remove_file(fixture._dir.path().join(directory).join("jmap.wasm"))
            .expect("remove the installed marker");
    }

    let error = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "s3cret")])
        .await
        .expect_err("an unidentifiable extension cannot be written");
    assert!(matches!(
        error,
        crate::extensions::ExtensionError::NotInstalled(_)
    ));
    assert!(
        !fixture
            .secrets
            .exists("test", "token")
            .await
            .expect("store readable"),
        "no credential is written when the grant obligation cannot be recorded"
    );
}

/// Readiness does not trust a token whose grant purge is still pending.
#[tokio::test]
async fn a_pending_purge_reports_needs_auth() {
    let fixture = build_fixture("jmap", OAUTH_TOOL_MANIFEST);
    fixture
        .secrets
        .create("test", CreateSecretParams::new("api_token", "old"))
        .await
        .expect("store a token");
    fixture
        .manager
        .record_oauth_purge_pending("jmap")
        .await
        .expect("record the obligation");

    assert_eq!(
        fixture
            .manager
            .check_tool_auth_status("jmap")
            .await
            .expect("auth status"),
        ToolAuthState::NeedsAuth
    );
}

/// A marker read failure during authentication stops before OAuth starts.
#[cfg(all(feature = "libsql", feature = "test-helpers"))]
#[tokio::test]
async fn a_marker_read_failure_stops_authentication() {
    use crate::secrets::CreateSecretParams;

    let fixture = build_fixture_with(
        "jmap",
        OAUTH_TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_exists_after(2))),
    );
    fixture
        .secrets
        .create("test", CreateSecretParams::new("api_token", "existing"))
        .await
        .expect("seed the stored token");

    let error = fixture
        .manager
        .auth("jmap", None)
        .await
        .expect_err("a marker read failure must fail authentication");
    assert!(
        error.to_string().contains("purge state"),
        "the marker error is surfaced: {error}"
    );
}
