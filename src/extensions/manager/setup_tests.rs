//! Manager-level setup tests: submission planning and execution.

use crate::extensions::ExtensionError;
use crate::extensions::setup::EndpointState;

use super::setup_fixture::{
    assert_secret_is_stored, clear_op, endpoint, endpoint_op, fixture, secret_op,
};

#[tokio::test]
async fn a_mixed_submission_routes_each_field() {
    let fixture = fixture();
    let result = fixture
        .manager
        .apply_setup(
            "jmap",
            vec![
                secret_op("token", "s3cret"),
                endpoint_op("calendar", "https://mail.example.com/caldav"),
            ],
        )
        .await
        .expect("submission applies");

    assert_secret_is_stored(&result, "token");
    assert!(result.credentials_changed());
    assert!(result.snapshot().ready());
    assert_eq!(
        result.snapshot().endpoint_state(&endpoint("calendar")),
        Some(EndpointState::Configured)
    );
    assert!(!fixture.repository.stored().await.is_empty());
}

#[tokio::test]
async fn a_rejected_batch_writes_nothing() {
    let fixture = fixture();
    let error = fixture
        .manager
        .apply_setup(
            "jmap",
            vec![
                secret_op("token", "s3cret"),
                endpoint_op("calendar", "http://insecure.example.com/"),
            ],
        )
        .await
        .expect_err("insecure scheme is rejected");

    assert!(matches!(
        error,
        ExtensionError::SetupRejected {
            category: "endpoint_insecure_scheme",
            ..
        }
    ));
    assert!(
        !fixture
            .secrets
            .exists("test", "token")
            .await
            .expect("exists")
    );
    assert!(fixture.repository.stored().await.is_empty());
}

#[tokio::test]
async fn duplicate_operations_are_rejected() {
    let fixture = fixture();
    let error = fixture
        .manager
        .apply_setup(
            "jmap",
            vec![
                endpoint_op("calendar", "https://mail.example.com/caldav"),
                clear_op("calendar"),
            ],
        )
        .await
        .expect_err("duplicate operation");

    assert!(matches!(
        error,
        ExtensionError::SetupRejected {
            category: "duplicate_operation",
            ..
        }
    ));
}
