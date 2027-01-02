//! HTTP contract tests for setup recovery: unknown readiness and the stable
//! rejection categories produced when a write or grant cleanup goes wrong.

#[cfg(all(feature = "libsql", feature = "test-helpers"))]
use std::sync::Arc;

#[cfg(all(feature = "libsql", feature = "test-helpers"))]
use axum::http::StatusCode;

#[cfg(all(feature = "libsql", feature = "test-helpers"))]
use crate::extensions::manager::setup_failing_store::FailingSecretsStore;

#[cfg(all(feature = "libsql", feature = "test-helpers"))]
use super::extensions_setup::{
    OAUTH_TOOL_MANIFEST, TOOL_MANIFEST, send, setup_fixture_with, setup_router,
};

#[cfg(all(feature = "libsql", feature = "test-helpers"))]
#[tokio::test]
async fn a_rejected_submission_with_an_unreadable_store_reports_unknown_readiness() {
    let fixture = setup_fixture_with(TOOL_MANIFEST, Some(Arc::new(FailingSecretsStore::new())));
    let body = serde_json::json!({"secrets": {"token": "s3cret"}}).to_string();
    let (status, response) = send(setup_router(fixture.state), "POST", Some(&body)).await;

    assert_eq!(status, StatusCode::OK);
    let json: serde_json::Value = serde_json::from_str(&response).expect("json");
    assert_eq!(json["success"], false);
    assert_eq!(json["category"], "internal_error");
    assert_eq!(json["ready"], false);
    assert_eq!(
        json["readiness_known"], false,
        "an unreadable store is unknown readiness, not a not-ready answer"
    );
    assert_eq!(json["endpoints"], serde_json::json!([]));
    assert_eq!(json["blockers"], serde_json::json!([]));
}

#[cfg(all(feature = "libsql", feature = "test-helpers"))]
#[tokio::test]
async fn a_rejected_submission_reports_unknown_readiness_when_readiness_fails() {
    let fixture = setup_fixture_with(
        OAUTH_TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_exists())),
    );
    let body = serde_json::json!({"secrets": {"bogus": "value"}}).to_string();
    let (status, response) = send(setup_router(fixture.state), "POST", Some(&body)).await;

    assert_eq!(status, StatusCode::OK);
    let json: serde_json::Value = serde_json::from_str(&response).expect("json");
    assert_eq!(json["category"], "undeclared_field");
    assert_eq!(json["ready"], false);
    assert_eq!(
        json["readiness_known"], false,
        "a failed readiness recomputation is reported as unknown"
    );
    assert_eq!(
        json["endpoints"][0]["name"], "calendar",
        "the known snapshot fields are still returned"
    );
    assert!(
        json["blockers"]
            .as_array()
            .is_some_and(|blockers| !blockers.is_empty()),
        "the known blockers are still returned"
    );
}

#[cfg(all(feature = "libsql", feature = "test-helpers"))]
#[tokio::test]
async fn a_state_unknown_write_reports_its_category() {
    let fixture = setup_fixture_with(
        TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_reads_after_write())),
    );
    let body = serde_json::json!({"secrets": {"token": "s3cret"}}).to_string();
    let (status, response) = send(setup_router(fixture.state), "POST", Some(&body)).await;

    assert_eq!(status, StatusCode::OK);
    let json: serde_json::Value = serde_json::from_str(&response).expect("json");
    assert_eq!(json["success"], false);
    assert_eq!(json["category"], "state_unknown");
    assert_eq!(json["ready"], false);
    assert_eq!(json["readiness_known"], false);
    assert_eq!(json["outcomes"][0]["outcome"], "stored");
}

#[cfg(all(feature = "libsql", feature = "test-helpers"))]
#[tokio::test]
async fn an_ambiguous_write_reports_its_category() {
    let fixture = setup_fixture_with(
        TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_writes_and_deletes())),
    );
    let body = serde_json::json!({"secrets": {"token": "s3cret"}}).to_string();
    let (status, response) = send(setup_router(fixture.state), "POST", Some(&body)).await;

    assert_eq!(status, StatusCode::OK);
    let json: serde_json::Value = serde_json::from_str(&response).expect("json");
    assert_eq!(json["success"], false);
    assert_eq!(json["category"], "write_indeterminate");
    assert_eq!(json["outcomes"][0]["outcome"], "indeterminate");
    assert_eq!(
        json["readiness_known"], true,
        "the read-back succeeded even though the write was ambiguous"
    );
}

#[cfg(all(feature = "libsql", feature = "test-helpers"))]
#[tokio::test]
async fn a_failed_grant_cleanup_reports_its_category() {
    let fixture = setup_fixture_with(
        OAUTH_TOOL_MANIFEST,
        Some(Arc::new(FailingSecretsStore::failing_deletes())),
    );
    let body = serde_json::json!({"secrets": {"token": "s3cret"}}).to_string();
    let (status, response) = send(setup_router(fixture.state), "POST", Some(&body)).await;

    assert_eq!(status, StatusCode::OK);
    let json: serde_json::Value = serde_json::from_str(&response).expect("json");
    assert_eq!(json["success"], false);
    assert_eq!(json["category"], "grant_cleanup_failed");
    assert_eq!(json["ready"], false);
    assert_eq!(json["readiness_known"], true);
    assert!(
        json["message"]
            .as_str()
            .is_some_and(|message| message.contains("could not be cleared")),
        "the message names the failed grant cleanup: {:?}",
        json["message"]
    );
}
