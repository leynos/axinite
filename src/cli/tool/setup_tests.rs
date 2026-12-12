//! Setup-schema classification and OAuth-cleanup tests.

use super::{classify_setup_fields, purge_cli_oauth_grant};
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
