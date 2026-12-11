//! Readiness tests for token-authoritative auth and activation gating.
//!
//! Separate from `setup_readiness_tests` so each module stays inside the
//! repository's module-length budget.

use super::setup_failing_store::FailingSecretsStore;
use super::setup_fixture::{build_fixture, build_fixture_with, fixture, secret_op};
use crate::extensions::{CompletedOutcome, ExtensionError, ToolAuthState};
use crate::secrets::CreateSecretParams;
use std::sync::Arc;

/// A tool with a token-authoritative auth section plus an intermediate
/// client credential that the auth contract does not require.
const AUTH_TOOL_MANIFEST: &str = r#"{
  "auth": {
    "secret_name": "api_token",
    "display_name": "Example",
    "oauth": {
      "authorization_url": "https://example.com/authorize",
      "token_url": "https://example.com/token"
    }
  },
  "setup": {
    "fields": [
      {"type": "secret", "name": "client_id", "prompt": "Client id"}
    ]
  }
}"#;

/// A tool whose only declared credential is optional.
const OPTIONAL_SECRET_MANIFEST: &str = r#"{
  "setup": {
    "fields": [
      {"type": "secret", "name": "optional_key", "prompt": "Optional key", "optional": true}
    ]
  }
}"#;

/// A tool with an auth section and a required endpoint.
const AUTH_ENDPOINT_MANIFEST: &str = r#"{
  "auth": {
    "secret_name": "api_token",
    "display_name": "Example"
  },
  "setup": {
    "fields": [
      {"type": "endpoint", "name": "calendar", "kind": "caldav", "prompt": "Calendar URL"}
    ]
  }
}"#;

#[tokio::test]
async fn a_valid_token_keeps_intermediate_credentials_optional() {
    let fixture = build_fixture("jmap", AUTH_TOOL_MANIFEST);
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
        ToolAuthState::Ready,
        "the token is authoritative; client_id must not newly block it"
    );
    assert!(
        fixture
            .manager
            .setup_readiness("jmap")
            .await
            .expect("readiness"),
        "a token-authenticated tool with no endpoint requirement is ready"
    );
}

#[tokio::test]
async fn a_valid_token_cannot_bypass_a_missing_required_endpoint() {
    let fixture = build_fixture("jmap", AUTH_ENDPOINT_MANIFEST);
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
        "endpoint declarations are always checked"
    );
    assert!(
        !fixture
            .manager
            .setup_readiness("jmap")
            .await
            .expect("readiness")
    );
}

#[tokio::test]
async fn an_unreadable_optional_secret_blocks_readiness() {
    let fixture = build_fixture_with(
        "jmap",
        OPTIONAL_SECRET_MANIFEST,
        Some(Arc::new(FailingSecretsStore::new())),
    );

    assert!(
        fixture
            .manager
            .check_tool_auth_status("jmap")
            .await
            .is_err(),
        "a failed optional-secret read is an error, not a state"
    );
    assert!(
        fixture.manager.setup_readiness("jmap").await.is_err(),
        "an unreadable store is an error, not a readiness verdict"
    );
}

#[tokio::test]
async fn activation_is_refused_while_a_required_endpoint_is_missing() {
    let fixture = fixture();
    let error = fixture
        .manager
        .activate("jmap")
        .await
        .expect_err("activation must be gated on setup");

    assert!(
        matches!(&error, ExtensionError::ActivationFailed(message)
            if message.contains("endpoint:calendar (missing)")),
        "the refusal names the blocker by declaration: {error}"
    );
}

#[tokio::test]
async fn an_unparsable_capabilities_file_is_not_ready() {
    let fixture = build_fixture("jmap", "{ this is not valid json");

    let error = fixture
        .manager
        .setup_snapshot("jmap")
        .await
        .expect_err("an unreadable installed manifest is not an absence");
    assert!(
        matches!(&error, ExtensionError::Other(message) if message.contains("cannot be parsed")),
        "the failure names the manifest: {error}"
    );
}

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

#[tokio::test]
async fn a_failed_oauth_purge_is_reported_without_activation() {
    let fixture = build_fixture_with(
        "jmap",
        OAUTH_TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_deletes())),
    );

    let application = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "s3cret")])
        .await
        .expect("the submission returns a reported result");

    assert!(
        !application.activated(),
        "a failed grant purge must not be followed by activation"
    );
    assert!(!application.succeeded());
    assert_eq!(application.category(), Some("grant_cleanup_failed"));
    assert!(
        application
            .error()
            .unwrap_or_default()
            .contains("could not be cleared"),
        "the failure names the grant cleanup: {:?}",
        application.error()
    );
    assert!(matches!(
        application.kind(),
        crate::extensions::SetupOutcomeKind::GrantCleanupFailed { .. }
    ));
}

/// A tool with an auth section and a required non-OAuth secret.
const AUTH_API_KEY_MANIFEST: &str = r#"{
  "auth": {
    "secret_name": "api_token",
    "display_name": "Example"
  },
  "setup": {
    "fields": [
      {"type": "secret", "name": "api_key", "prompt": "API key"}
    ]
  }
}"#;

#[tokio::test]
async fn a_token_does_not_satisfy_an_unrelated_required_secret() {
    let fixture = build_fixture("jmap", AUTH_API_KEY_MANIFEST);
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
        "api_key is a setup obligation, not an intermediate OAuth field"
    );
    assert!(
        !fixture
            .manager
            .setup_readiness("jmap")
            .await
            .expect("readiness")
    );

    fixture
        .secrets
        .create("test", CreateSecretParams::new("api_key", "key-value"))
        .await
        .expect("store the API key");
    assert_eq!(
        fixture
            .manager
            .check_tool_auth_status("jmap")
            .await
            .expect("auth status"),
        ToolAuthState::Ready
    );
    assert!(
        fixture
            .manager
            .setup_readiness("jmap")
            .await
            .expect("readiness")
    );
}

#[tokio::test]
async fn a_pending_grant_purge_is_retried_on_the_next_submission() {
    let fixture = build_fixture_with(
        "jmap",
        OAUTH_TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_deletes_once())),
    );

    let first = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "s3cret")])
        .await
        .expect("the first submission reports its result");
    assert!(!first.succeeded(), "the purge failure is reported");
    assert!(
        fixture
            .manager
            .oauth_purge_pending("jmap")
            .await
            .expect("marker readable"),
        "the pending purge is durable"
    );

    // A later submission that writes no credential must still retry the purge
    // before activating.
    let second = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "   ")])
        .await
        .expect("the retry submission reports its result");
    assert!(second.succeeded(), "the retried purge succeeds");
    // The fixture's no-op activation always fails, so the proof that the
    // purge was retried is the cleared marker plus a fully successful result.
    assert!(matches!(
        second.completed_outcome(),
        Some(CompletedOutcome::ToolActivationFailed)
    ));
    assert!(
        !fixture
            .manager
            .oauth_purge_pending("jmap")
            .await
            .expect("marker readable"),
        "the marker is cleared after a successful purge"
    );
}

#[tokio::test]
async fn a_missing_capabilities_file_is_vacuously_ready() {
    let fixture = build_fixture("jmap", AUTH_API_KEY_MANIFEST);
    let cap_path = fixture
        ._dir
        .path()
        .join("tools")
        .join("jmap.capabilities.json");
    ambient_fs::remove_file(&cap_path).expect("remove the manifest");

    let snapshot = fixture
        .manager
        .setup_snapshot("jmap")
        .await
        .expect("a missing manifest has no declarations");
    assert!(snapshot.declarations().is_empty());
    assert!(
        fixture
            .manager
            .setup_readiness("jmap")
            .await
            .expect("readiness"),
        "no declarations means no unmet requirement"
    );
}

/// A tool that declares its OAuth client credentials only through typed
/// `fields`.
const TYPED_OAUTH_MANIFEST: &str = r#"{
  "auth": {
    "secret_name": "google_oauth_token",
    "oauth": {
      "authorization_url": "https://example.com/authorize",
      "token_url": "https://example.com/token"
    }
  },
  "setup": {
    "fields": [
      {"type": "secret", "name": "google_client_id", "prompt": "Google OAuth client identifier"},
      {"type": "secret", "name": "google_client_secret", "prompt": "Google OAuth client secret value"}
    ]
  }
}"#;

#[tokio::test]
async fn typed_oauth_client_credentials_are_found() {
    let fixture = build_fixture("jmap", TYPED_OAUTH_MANIFEST);

    let (client_id, client_secret) = fixture.manager.find_setup_credential_names("jmap").await;

    assert_eq!(
        client_id.map(|(name, _)| name).as_deref(),
        Some("google_client_id")
    );
    assert_eq!(
        client_secret.map(|(name, _)| name).as_deref(),
        Some("google_client_secret")
    );
}
