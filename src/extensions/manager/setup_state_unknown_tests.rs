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
