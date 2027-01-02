//! Setup-schema classification and OAuth-cleanup tests.

use super::super::grant_purge::purge_cli_oauth_grant;
use super::classify_setup_fields;
use crate::secrets::{CreateSecretParams, InMemorySecretsStore, NativeSecretsStore, SecretsCrypto};
use crate::testing::credentials::TEST_CRYPTO_KEY;
use crate::tools::wasm::CapabilitiesFile;

#[test]
fn a_typed_only_manifest_is_not_mistaken_for_no_setup() {
    let caps = CapabilitiesFile::from_json(
        r#"{
          "setup": {
            "fields": [
              {"type": "secret", "name": "token", "prompt": "API token"},
              {"type": "endpoint", "name": "calendar", "kind": "caldav", "prompt": "Calendar URL"}
            ]
          }
        }"#,
    )
    .expect("valid capabilities");

    let setup = caps.setup.as_ref().expect("setup section");
    let (secrets, endpoints) = classify_setup_fields(setup).expect("classifies");

    assert_eq!(secrets.len(), 1, "the typed secret is declared");
    assert_eq!(endpoints.len(), 1, "the typed endpoint is declared");
}

#[test]
fn a_legacy_manifest_is_classified_as_secrets_only() {
    let caps = CapabilitiesFile::from_json(
        r#"{
          "setup": {
            "required_secrets": [
              {"name": "token", "prompt": "API token"}
            ]
          }
        }"#,
    )
    .expect("valid capabilities");

    let setup = caps.setup.as_ref().expect("setup section");
    let (secrets, endpoints) = classify_setup_fields(setup).expect("classifies");

    assert_eq!(secrets.len(), 1);
    assert!(endpoints.is_empty());
}

#[tokio::test]
async fn a_credential_change_clears_the_previous_oauth_grant() {
    let crypto = SecretsCrypto::new(secrecy::SecretString::from(TEST_CRYPTO_KEY.to_string()))
        .expect("test key");
    let store = InMemorySecretsStore::new(std::sync::Arc::new(crypto));
    for name in [
        "google_oauth_token",
        "google_oauth_token_scopes",
        "google_oauth_token_refresh_token",
    ] {
        NativeSecretsStore::create(&store, "user", CreateSecretParams::new(name, "old"))
            .await
            .expect("store the grant entry");
    }

    purge_cli_oauth_grant(&store, "user", "tool", Some("google_oauth_token"))
        .await
        .expect("purge");

    for name in [
        "google_oauth_token",
        "google_oauth_token_scopes",
        "google_oauth_token_refresh_token",
    ] {
        assert!(
            !NativeSecretsStore::exists(&store, "user", name)
                .await
                .expect("readable"),
            "{name} must be removed"
        );
    }
}

#[tokio::test]
async fn a_grant_that_is_already_absent_is_not_an_error() {
    let crypto = SecretsCrypto::new(secrecy::SecretString::from(TEST_CRYPTO_KEY.to_string()))
        .expect("test key");
    let store = InMemorySecretsStore::new(std::sync::Arc::new(crypto));

    purge_cli_oauth_grant(&store, "user", "tool", Some("google_oauth_token"))
        .await
        .expect("delete returning false is not a failure");
}

#[tokio::test]
async fn a_failed_purge_attempts_every_entry_and_reports_retry_guidance() {
    let store =
        crate::extensions::manager::setup_failing_store::FailingSecretsStore::failing_deletes();

    let error = purge_cli_oauth_grant(&store, "user", "tool", Some("google_oauth_token"))
        .await
        .expect_err("the failed purge is reported");

    let message = error.to_string();
    assert!(message.contains("new credential was saved"), "{message}");
    assert!(message.contains("rerun"), "{message}");
    assert_eq!(
        store.delete_attempts(),
        3,
        "every grant entry is attempted even after a failure"
    );
}

#[tokio::test]
async fn a_recorded_purge_is_finished_before_any_prompt_is_asked() {
    let crypto = SecretsCrypto::new(secrecy::SecretString::from(TEST_CRYPTO_KEY.to_string()))
        .expect("test key");
    let store = InMemorySecretsStore::new(std::sync::Arc::new(crypto));
    for name in [
        "tool_oauth_purge_pending",
        "google_oauth_token",
        "google_oauth_token_scopes",
        "google_oauth_token_refresh_token",
    ] {
        NativeSecretsStore::create(&store, "user", CreateSecretParams::new(name, "old"))
            .await
            .expect("seed the store");
    }

    super::super::grant_purge::finish_pending_cli_purge(
        &store,
        "user",
        "tool",
        Some("google_oauth_token"),
    )
    .await
    .expect("the recorded purge is retried");

    for name in [
        "tool_oauth_purge_pending",
        "google_oauth_token",
        "google_oauth_token_scopes",
        "google_oauth_token_refresh_token",
    ] {
        assert!(
            !NativeSecretsStore::exists(&store, "user", name)
                .await
                .expect("readable"),
            "{name} must be removed by the retry"
        );
    }
}

#[tokio::test]
async fn a_clean_recorded_purge_keeps_the_new_grant() {
    let crypto = SecretsCrypto::new(secrecy::SecretString::from(TEST_CRYPTO_KEY.to_string()))
        .expect("test key");
    let store = InMemorySecretsStore::new(std::sync::Arc::new(crypto));

    super::super::grant_purge::finish_pending_cli_purge(
        &store,
        "user",
        "tool",
        Some("google_oauth_token"),
    )
    .await
    .expect("no marker means nothing to retry");

    assert!(
        !NativeSecretsStore::exists(&store, "user", "tool_oauth_purge_pending")
            .await
            .expect("readable"),
        "an absent marker is not created by a no-op retry"
    );
}

#[tokio::test]
async fn a_credential_write_is_refused_when_the_purge_cannot_be_recorded() {
    // The store fails every create, so the obligation marker cannot be
    // recorded. The write must not proceed: a saved credential with no
    // durable obligation could keep an old grant alive.
    let store = crate::extensions::manager::setup_failing_store::FailingSecretsStore::failing_marker_creates();

    let error = super::super::grant_purge::record_cli_purge_obligation(
        &store,
        "user",
        "tool",
        Some("google_oauth_token"),
    )
    .await
    .expect_err("the obligation cannot be recorded");

    assert!(
        error.to_string().contains("could not be recorded"),
        "{error}"
    );
    assert_eq!(
        store.create_attempts(),
        1,
        "exactly one attempt is made, and it is the obligation marker"
    );
}

#[tokio::test]
async fn a_failed_purge_is_finished_by_a_later_rerun() {
    let crypto = SecretsCrypto::new(secrecy::SecretString::from(TEST_CRYPTO_KEY.to_string()))
        .expect("test key");
    let store = InMemorySecretsStore::new(std::sync::Arc::new(crypto));
    for name in [
        "google_oauth_token",
        "google_oauth_token_scopes",
        "google_oauth_token_refresh_token",
    ] {
        NativeSecretsStore::create(&store, "user", CreateSecretParams::new(name, "old"))
            .await
            .expect("seed the grant entry");
    }

    super::super::grant_purge::record_cli_purge_obligation(
        &store,
        "user",
        "tool",
        Some("google_oauth_token"),
    )
    .await
    .expect("record the obligation");

    // Simulate an interrupted run: the obligation exists, the grant does not
    // yet. The next invocation must finish it without replacing anything.
    super::super::grant_purge::finish_pending_cli_purge(
        &store,
        "user",
        "tool",
        Some("google_oauth_token"),
    )
    .await
    .expect("the retry finishes the purge");

    for name in [
        "tool_oauth_purge_pending",
        "google_oauth_token",
        "google_oauth_token_scopes",
        "google_oauth_token_refresh_token",
    ] {
        assert!(
            !NativeSecretsStore::exists(&store, "user", name)
                .await
                .expect("readable"),
            "{name} must be removed by the retry"
        );
    }
}
