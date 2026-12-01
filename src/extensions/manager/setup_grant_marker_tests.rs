//! The OAuth grant purge must not report success while its marker remains.
//!
//! A leftover marker makes a later endpoint-only submission purge again, so
//! the failure is reported and the user's retry clears it.

use std::sync::Arc;

use super::setup_failing_store::FailingSecretsStore;
use super::setup_fixture::{build_fixture_with, secret_op};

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
