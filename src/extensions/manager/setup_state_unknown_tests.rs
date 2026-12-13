//! A failed post-write read-back is reported as unknown, never as success.
//!
//! The recorded outcomes remain the truth about what was attempted, so the
//! application keeps them and marks only the resulting state as unknown.

use std::sync::Arc;

use super::setup_failing_store::FailingSecretsStore;
use super::setup_fixture::{TOOL_MANIFEST, build_fixture_with, secret_op};

/// A successful write followed by an unreadable store reports unknown state.
#[tokio::test]
async fn a_failed_read_back_after_a_write_is_state_unknown() {
    let fixture = build_fixture_with(
        "jmap",
        TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_reads_after_write())),
    );

    let application = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "s3cret")])
        .await
        .expect("the submission returns a reported result");

    assert_eq!(application.category(), Some("state_unknown"));
    assert!(!application.succeeded());
    assert!(
        !application.activated(),
        "an unknown state must not activate"
    );
    assert!(
        !application.readiness_known(),
        "the read-back failure is reported as unknown"
    );
}

/// An OAuth tool whose marker read fails after a write keeps its outcomes.
#[tokio::test]
async fn an_oauth_marker_read_failure_after_a_write_keeps_outcomes() {
    const OAUTH_MANIFEST: &str = r#"{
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
    let fixture = build_fixture_with(
        "jmap",
        OAUTH_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_reads_after_write())),
    );

    let application = fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "s3cret")])
        .await
        .expect("the submission returns a reported result");

    assert!(!application.succeeded());
    assert!(!application.activated());
    assert_eq!(application.category(), Some("state_unknown"));
    assert_eq!(
        application.outcomes().len(),
        1,
        "the recorded field outcome survives the marker-read failure"
    );
}

/// A failed read-back is logged and counted with bounded labels.
#[cfg(feature = "metrics")]
#[tokio::test]
#[tracing_test::traced_test]
async fn a_failed_read_back_is_logged_and_counted() {
    let _guard = crate::testing::metrics::record();
    let fixture = build_fixture_with(
        "jmap",
        TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_reads_after_write())),
    );

    fixture
        .manager
        .apply_setup("jmap", vec![secret_op("token", "s3cret")])
        .await
        .expect("the submission returns a reported result");

    assert_eq!(
        crate::testing::metrics::counter_with(
            "axinite.endpoint_setup.events",
            ("operation", "read_back"),
            ("outcome", "state_unknown")
        ),
        1,
        "the read-back failure is counted"
    );
    assert_eq!(
        crate::testing::metrics::counter_with(
            "axinite.endpoint_setup.events",
            ("operation", "submission"),
            ("outcome", "state_unknown")
        ),
        1,
        "the submission outcome is counted"
    );
    assert!(
        logs_contain("settle_setup"),
        "the read-back failure is logged"
    );
}
