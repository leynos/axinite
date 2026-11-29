//! Manager-level setup tests: readiness, store failures, and removal.

use super::setup_failing_store::FailingSecretsStore;
use super::setup_fixture::{
    build_fixture, build_fixture_with, channel_fixture, credential, endpoint, endpoint_op, fixture,
    fixture_with_store, secret_op,
};
use crate::extensions::setup::{BindingScope, EndpointState, FieldKey, FieldKeyKind};
use crate::extensions::{ExtensionError, FieldOutcome, ToolAuthState};
use crate::secrets::CreateSecretParams;
use std::sync::Arc;

#[tokio::test]
async fn a_missing_required_endpoint_blocks_readiness() {
    let fixture = fixture();
    let result = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "s3cret")])
        .await
        .expect("submission applies");

    assert!(!result.snapshot().ready());
    assert!(!result.activated());
    let blockers = result.snapshot().blockers();
    assert_eq!(blockers.len(), 1);
    assert_eq!(
        blockers[0].field(),
        &FieldKey::Endpoint(endpoint("calendar"))
    );
    assert!(result.message().contains("endpoint:calendar (missing)"));
}

#[tokio::test]
async fn a_corrupt_optional_endpoint_blocks_readiness() {
    let fixture = fixture();
    fixture
        .manager
        .apply_setup(
            "jmap",
            vec![
                secret_op("token", "s3cret"),
                endpoint_op("contacts", "https://mail.example.com/carddav"),
            ],
        )
        .await
        .expect("submission applies");
    let scope = BindingScope::new("test", "jmap");
    fixture
        .repository
        .mutate_row(&scope, "contacts", |record| {
            record.encrypted_value[0] ^= 0xff;
        })
        .await;

    let snapshot = fixture
        .manager
        .setup_snapshot("jmap")
        .await
        .expect("snapshot");
    assert_eq!(
        snapshot.endpoint_state(&endpoint("contacts")),
        Some(EndpointState::Corrupt)
    );
    assert!(
        !snapshot.ready(),
        "a corrupt optional endpoint still blocks"
    );
}

#[tokio::test]
async fn an_endpoint_only_edit_does_not_change_credentials() {
    let fixture = fixture();
    let result = fixture
        .manager
        .apply_setup(
            "jmap",
            vec![endpoint_op("calendar", "https://mail.example.com/caldav")],
        )
        .await
        .expect("submission applies");

    assert!(!result.credentials_changed());
    assert!(result.snapshot().secret_provided(&credential("token")) == Some(false));
}

#[tokio::test]
async fn a_blank_secret_keeps_the_stored_value() {
    let fixture = fixture();
    fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "original")])
        .await
        .expect("first submission applies");
    let result = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "   ")])
        .await
        .expect("blank submission applies");

    let field = FieldKey::Secret(credential("token"));
    assert!(
        result
            .outcomes()
            .iter()
            .any(|report| report.field() == &field && report.outcome() == FieldOutcome::Kept)
    );
    let stored = fixture
        .secrets
        .get_decrypted("test", "token")
        .await
        .expect("decrypts");
    assert_eq!(stored.expose(), "original");
}

#[tokio::test]
async fn a_refused_write_is_indeterminate_and_later_effects_skip() {
    let fixture = fixture();
    fixture.repository.fail_writes();
    let result = fixture
        .manager
        .apply_setup(
            "jmap",
            vec![
                endpoint_op("calendar", "https://mail.example.com/caldav"),
                secret_op("token", "s3cret"),
            ],
        )
        .await
        .expect("the snapshot still reads");

    let outcomes: Vec<FieldOutcome> = result
        .outcomes()
        .iter()
        .map(|report| report.outcome())
        .collect();
    assert_eq!(
        outcomes,
        vec![FieldOutcome::Indeterminate, FieldOutcome::Skipped]
    );
    assert!(!result.snapshot().ready());
    // An ambiguous write must never be reported as success or followed by
    // activation.
    assert!(!result.succeeded());
    assert!(!result.activated());
    assert!(result.readiness_known());
}

#[tokio::test]
async fn a_secret_store_failure_is_not_readiness() {
    let fixture = fixture_with_store(Arc::new(FailingSecretsStore::new()));
    let error = fixture
        .manager
        .setup_snapshot("jmap")
        .await
        .expect_err("an unreadable credential store is an error");
    assert!(matches!(
        error,
        ExtensionError::Other(message) if message.contains("Credential storage is unavailable")
    ));
}

#[tokio::test]
async fn removal_clears_the_extension_bindings() {
    let fixture = fixture();
    fixture
        .manager
        .apply_setup(
            "jmap",
            vec![endpoint_op("calendar", "https://mail.example.com/caldav")],
        )
        .await
        .expect("submission applies");
    assert_eq!(fixture.repository.stored().await.len(), 1);

    fixture
        .manager
        .remove("jmap")
        .await
        .expect("removal succeeds");

    assert!(
        fixture.repository.stored().await.is_empty(),
        "removal must delete the extension's endpoint bindings"
    );
}

#[tokio::test]
async fn a_failed_binding_cleanup_leaves_removal_retryable() {
    let fixture = fixture();
    fixture
        .manager
        .apply_setup(
            "jmap",
            vec![endpoint_op("calendar", "https://mail.example.com/caldav")],
        )
        .await
        .expect("submission applies");

    let wasm_path = fixture._dir.path().join("tools").join("jmap.wasm");
    assert!(wasm_path.exists(), "fixture installed the tool");

    fixture.repository.fail_scope_cleanup_once();
    let error = fixture
        .manager
        .remove("jmap")
        .await
        .expect_err("a refused cleanup must be reported");
    assert!(
        error
            .to_string()
            .contains("endpoint binding cleanup failed"),
        "the failure must name the cleanup: {error}"
    );
    assert!(
        wasm_path.exists(),
        "the files must survive a failed cleanup so removal can be retried"
    );

    fixture
        .manager
        .remove("jmap")
        .await
        .expect("the retry succeeds");
    assert!(
        fixture.repository.stored().await.is_empty(),
        "the retry clears the bindings"
    );
    assert!(!wasm_path.exists(), "the retry deletes the tool files");
}

#[tokio::test]
async fn an_unreadable_store_is_an_error_not_an_absence() {
    let fixture = fixture();
    fixture.repository.fail_operations();
    let error = fixture
        .manager
        .setup_snapshot("jmap")
        .await
        .expect_err("a failed read is not readiness");

    assert!(matches!(
        error,
        ExtensionError::Other(message) if message.contains("storage unavailable")
    ));
}

#[tokio::test]
async fn a_channel_secret_is_auto_generated_at_its_declared_length() {
    let fixture = channel_fixture();
    let result = fixture
        .manager
        .apply_setup("demo-channel", vec![secret_op("api_key", "key")])
        .await
        .expect("submission applies");

    let generated = fixture
        .secrets
        .get_decrypted("test", "webhook_secret")
        .await
        .expect("generated");
    assert_eq!(generated.expose().len(), 32, "16 bytes hex-encoded");
    assert!(result.snapshot().ready());
    assert!(
        result
            .outcomes()
            .iter()
            .any(|report| report.field().kind() == FieldKeyKind::Secret
                && report.field().as_str() == "webhook_secret"
                && report.outcome() == FieldOutcome::Stored)
    );
}

/// A tool with a token-authoritative auth section plus an intermediate
/// client credential that the auth contract does not require.
const AUTH_TOOL_MANIFEST: &str = r#"{
  "auth": {
    "secret_name": "api_token",
    "display_name": "Example"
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
        fixture.manager.check_tool_auth_status("jmap").await,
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
        fixture.manager.check_tool_auth_status("jmap").await,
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

    assert_eq!(
        fixture.manager.check_tool_auth_status("jmap").await,
        ToolAuthState::NeedsSetup,
        "a failed optional-secret read must not look ready"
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
