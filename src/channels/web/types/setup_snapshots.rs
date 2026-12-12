//! `insta` snapshots for every typed setup response variant.
//!
//! Synthetic data only. Each snapshot is paired with an explicit assertion
//! that the sentinel endpoint URL and credential value never appear, so a
//! future field that serializes a submitted value fails here as well as in
//! the contract tests.

use super::SseEvent;
use super::setup::{
    EndpointFieldInfo, ExtensionSetupRequest, ExtensionSetupResponse, ExtensionSetupSubmitResponse,
    SecretFieldInfo, SetupBlockerInfo, SetupOutcomeInfo,
};

/// A value that must never be serialized on this path.
const SENTINEL_URL: &str = "https://sentinel.example.com/private/path";
/// A credential value that must never be serialized on this path.
const SENTINEL_SECRET: &str = "sentinel-secret-value";

fn secret(name: &str, prompt: &str, provided: bool) -> SecretFieldInfo {
    SecretFieldInfo {
        name: name.to_string(),
        prompt: prompt.to_string(),
        optional: false,
        provided,
        auto_generate: false,
    }
}

fn endpoint(name: &str, kind: &str, state: &str, optional: bool) -> EndpointFieldInfo {
    EndpointFieldInfo {
        name: name.to_string(),
        kind: kind.to_string(),
        prompt: format!("{name} URL"),
        optional,
        state: state.to_string(),
    }
}

fn blocker(field: &str, kind: &str, reason: &str) -> SetupBlockerInfo {
    SetupBlockerInfo {
        field: field.to_string(),
        kind: kind.to_string(),
        reason: reason.to_string(),
    }
}

fn outcome(field: &str, kind: &str, outcome: &str) -> SetupOutcomeInfo {
    SetupOutcomeInfo {
        field: field.to_string(),
        kind: kind.to_string(),
        outcome: outcome.to_string(),
    }
}

/// A value-free baseline for the submit response; each test overrides the
/// fields its scenario exercises.
fn submit_response() -> ExtensionSetupSubmitResponse {
    ExtensionSetupSubmitResponse {
        success: false,
        message: String::new(),
        activated: false,
        auth_url: None,
        category: None,
        readiness_known: true,
        ready: false,
        outcomes: Vec::new(),
        endpoints: Vec::new(),
        blockers: Vec::new(),
    }
}

fn assert_value_free(label: &str, value: &impl serde::Serialize) {
    let json = serde_json::to_string(value).expect("serialize");
    assert!(
        !json.contains(SENTINEL_URL),
        "{label} leaked the endpoint URL"
    );
    assert!(
        !json.contains(SENTINEL_SECRET),
        "{label} leaked the credential value"
    );
}

#[test]
fn setup_get_ready_schema_snapshot() {
    let response = ExtensionSetupResponse {
        name: "jmap".to_string(),
        kind: "wasm_tool".to_string(),
        secrets: vec![secret("token", "API token", true)],
        endpoints: vec![
            endpoint("calendar", "caldav", "configured", false),
            endpoint("contacts", "carddav", "missing", true),
        ],
        ready: true,
        blockers: Vec::new(),
    };
    assert_value_free("GET ready", &response);
    insta::assert_json_snapshot!(response);
}

#[test]
fn setup_get_blocked_schema_snapshot() {
    let response = ExtensionSetupResponse {
        name: "jmap".to_string(),
        kind: "wasm_tool".to_string(),
        secrets: vec![secret("token", "API token", false)],
        endpoints: vec![
            endpoint("calendar", "caldav", "stale", false),
            endpoint("contacts", "carddav", "corrupt", true),
        ],
        ready: false,
        blockers: vec![
            blocker("token", "secret", "missing"),
            blocker("calendar", "endpoint", "stale"),
            blocker("contacts", "endpoint", "corrupt"),
        ],
    };
    assert_value_free("GET blocked", &response);
    insta::assert_json_snapshot!(response);
}

#[test]
fn setup_submit_success_snapshot() {
    let response = ExtensionSetupSubmitResponse {
        success: true,
        message: "Configuration saved and tool 'jmap' activated.".to_string(),
        activated: true,
        ready: true,
        outcomes: vec![
            outcome("calendar", "endpoint", "stored"),
            outcome("token", "secret", "stored"),
        ],
        endpoints: vec![endpoint("calendar", "caldav", "configured", false)],
        ..submit_response()
    };
    assert_value_free("submit success", &response);
    insta::assert_json_snapshot!(response);
}

#[test]
fn setup_submit_partial_snapshot() {
    let response = ExtensionSetupSubmitResponse {
        message: "Configuration partially saved for 'jmap'. Some fields were not \
                  acknowledged; check them before retrying."
            .to_string(),
        outcomes: vec![
            outcome("calendar", "endpoint", "indeterminate"),
            outcome("token", "secret", "skipped"),
        ],
        endpoints: vec![endpoint("calendar", "caldav", "missing", false)],
        blockers: vec![blocker("calendar", "endpoint", "missing")],
        ..submit_response()
    };
    assert_value_free("submit partial", &response);
    insta::assert_json_snapshot!(response);
}

#[test]
fn setup_submit_rejected_snapshot() {
    let response = ExtensionSetupSubmitResponse {
        message: "Setup rejected: endpoint_insecure_scheme".to_string(),
        category: Some("endpoint_insecure_scheme".to_string()),
        readiness_known: false,
        ..submit_response()
    };
    assert_value_free("submit rejected", &response);
    insta::assert_json_snapshot!(response);
}

#[test]
fn setup_request_debug_redacts_values() {
    let raw = format!(
        r#"{{"secrets":{{"token":"{SENTINEL_SECRET}"}},
             "endpoints":{{"set":{{"calendar":"{SENTINEL_URL}"}},"clear":[]}}}}"#
    );
    let request: ExtensionSetupRequest = serde_json::from_str(&raw).expect("valid request");
    let debug = format!("{request:?}");
    assert!(!debug.contains(SENTINEL_URL), "Debug leaked the URL");
    assert!(!debug.contains(SENTINEL_SECRET), "Debug leaked the secret");
    assert!(
        debug.contains("1 value(s)"),
        "Debug reports counts: {debug}"
    );
}

#[test]
fn auth_completed_sse_snapshots() {
    let success = SseEvent::AuthCompleted {
        extension_name: "jmap".to_string(),
        success: true,
        message: "Configuration saved and tool 'jmap' activated.".to_string(),
    };
    let failure = SseEvent::AuthCompleted {
        extension_name: "jmap".to_string(),
        success: false,
        message: "Configuration partially saved for 'jmap'.".to_string(),
    };
    assert_value_free("SSE success", &success);
    assert_value_free("SSE failure", &failure);
    insta::assert_json_snapshot!("auth_completed_success", success);
    insta::assert_json_snapshot!("auth_completed_failure", failure);
}

#[test]
fn extension_status_sse_snapshot() {
    let active = SseEvent::ExtensionStatus {
        extension_name: "demo-channel".to_string(),
        status: "active".to_string(),
        message: None,
    };
    let failed = SseEvent::ExtensionStatus {
        extension_name: "demo-channel".to_string(),
        status: "failed".to_string(),
        message: Some("Activation failed".to_string()),
    };
    assert_value_free("SSE active", &active);
    assert_value_free("SSE failed", &failed);
    insta::assert_json_snapshot!(active);
    insta::assert_json_snapshot!(failed);
}
