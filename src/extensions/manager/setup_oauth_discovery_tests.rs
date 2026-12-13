//! OAuth client-credential discovery, including typed-only manifests.
//!
//! `find_setup_credential_names` feeds the OAuth client-id/secret lookup, so
//! these tests pin its typed-declaration handling and its error behaviour for
//! a manifest that normalization rejects.

use super::setup_fixture::build_fixture;
use crate::extensions::ExtensionError;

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
async fn a_typed_manifest_declares_its_oauth_client_credentials() {
    let fixture = build_fixture("jmap", TYPED_OAUTH_MANIFEST);
    let (client_id, client_secret) = fixture
        .manager
        .find_setup_credential_names("jmap")
        .await
        .expect("typed declarations are readable");

    assert_eq!(
        client_id.map(|(name, _)| name).as_deref(),
        Some("google_client_id")
    );
    assert_eq!(
        client_secret.map(|(name, _)| name).as_deref(),
        Some("google_client_secret")
    );
}

#[tokio::test]
async fn a_rejected_manifest_is_an_error_not_an_empty_credential_set() {
    // A declared name that collides with the host's OAuth purge marker is
    // rejected by normalization; the lookup must report that, not answer
    // "this tool declares no OAuth client credentials".
    let fixture = build_fixture(
        "jmap",
        r#"{
          "auth": {
            "secret_name": "google_oauth_token",
            "oauth": {
              "authorization_url": "https://example.com/authorize",
              "token_url": "https://example.com/token"
            }
          },
          "setup": {
            "fields": [
              {
                "type": "secret",
                "name": "jmap_oauth_purge_pending",
                "prompt": "Google OAuth client identifier"
              }
            ]
          }
        }"#,
    );

    let error = fixture
        .manager
        .find_setup_credential_names("jmap")
        .await
        .expect_err("a rejected declaration set is not an absence");
    assert!(
        matches!(&error, ExtensionError::Other(message)
            if message.contains("invalid setup declarations")),
        "the failure names the declarations: {error}"
    );
}
