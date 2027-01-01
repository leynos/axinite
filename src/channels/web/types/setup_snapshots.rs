//! `insta` snapshots for every typed setup response variant.
//!
//! These are shape tests over synthetic data: they pin the wire schema of each
//! response, so an added, removed, or renamed field is visible in review. They
//! cannot prove that a submitted value is never serialized, because every
//! struct here is built from literals this module controls. That non-leak
//! property is asserted against the real handler in
//! `src/channels/web/server/tests/extensions_setup.rs`, which submits a
//! sentinel secret and endpoint and inspects the response.

use super::SseEvent;
use super::setup::{
    EndpointFieldInfo, EndpointStateInfo, ExtensionSetupRequest, ExtensionSetupResponse,
    ExtensionSetupSubmitResponse, SecretFieldInfo, SetupBlockerInfo, SetupBlockerReason,
    SetupFieldKind, SetupFieldOutcome, SetupOutcomeInfo,
};

fn secret(name: &str, prompt: &str, provided: bool) -> SecretFieldInfo {
    SecretFieldInfo {
        name: name.to_string(),
        prompt: prompt.to_string(),
        optional: false,
        provided,
        auto_generate: false,
    }
}

fn endpoint(name: &str, kind: &str, state: EndpointStateInfo, optional: bool) -> EndpointFieldInfo {
    EndpointFieldInfo {
        name: name.to_string(),
        kind: kind.to_string(),
        prompt: format!("{name} URL"),
        optional,
        state,
    }
}

fn blocker(field: &str, kind: SetupFieldKind, reason: SetupBlockerReason) -> SetupBlockerInfo {
    SetupBlockerInfo {
        field: field.to_string(),
        kind,
        reason,
    }
}

fn outcome(field: &str, kind: SetupFieldKind, outcome: SetupFieldOutcome) -> SetupOutcomeInfo {
    SetupOutcomeInfo {
        field: field.to_string(),
        kind,
        outcome,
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

#[test]
fn setup_get_ready_schema_snapshot() {
    let response = ExtensionSetupResponse {
        name: "jmap".to_string(),
        kind: "wasm_tool".to_string(),
        secrets: vec![secret("token", "API token", true)],
        endpoints: vec![
            endpoint("calendar", "caldav", EndpointStateInfo::Configured, false),
            endpoint("contacts", "carddav", EndpointStateInfo::Missing, true),
        ],
        ready: true,
        blockers: Vec::new(),
    };
    insta::assert_json_snapshot!(response);
}

#[test]
fn setup_get_blocked_schema_snapshot() {
    let response = ExtensionSetupResponse {
        name: "jmap".to_string(),
        kind: "wasm_tool".to_string(),
        secrets: vec![secret("token", "API token", false)],
        endpoints: vec![
            endpoint("calendar", "caldav", EndpointStateInfo::Stale, false),
            endpoint("contacts", "carddav", EndpointStateInfo::Corrupt, true),
        ],
        ready: false,
        blockers: vec![
            blocker("token", SetupFieldKind::Secret, SetupBlockerReason::Missing),
            blocker(
                "calendar",
                SetupFieldKind::Endpoint,
                SetupBlockerReason::Stale,
            ),
            blocker(
                "contacts",
                SetupFieldKind::Endpoint,
                SetupBlockerReason::Corrupt,
            ),
        ],
    };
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
            outcome(
                "calendar",
                SetupFieldKind::Endpoint,
                SetupFieldOutcome::Stored,
            ),
            outcome("token", SetupFieldKind::Secret, SetupFieldOutcome::Stored),
        ],
        endpoints: vec![endpoint(
            "calendar",
            "caldav",
            EndpointStateInfo::Configured,
            false,
        )],
        ..submit_response()
    };
    insta::assert_json_snapshot!(response);
}

#[test]
fn setup_submit_partial_snapshot() {
    let response = ExtensionSetupSubmitResponse {
        message: "Configuration partially saved for 'jmap'. Some fields were not \
                  acknowledged; check them before retrying."
            .to_string(),
        outcomes: vec![
            outcome(
                "calendar",
                SetupFieldKind::Endpoint,
                SetupFieldOutcome::Indeterminate,
            ),
            outcome("token", SetupFieldKind::Secret, SetupFieldOutcome::Skipped),
        ],
        endpoints: vec![endpoint(
            "calendar",
            "caldav",
            EndpointStateInfo::Missing,
            false,
        )],
        blockers: vec![blocker(
            "calendar",
            SetupFieldKind::Endpoint,
            SetupBlockerReason::Missing,
        )],
        ..submit_response()
    };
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
    insta::assert_json_snapshot!(response);
}

#[test]
fn setup_request_debug_redacts_values() {
    // These sentinels do enter real data — they are deserialized from the wire
    // form — so this assertion can actually fail if `Debug` starts printing a
    // submitted value.
    const SENTINEL_URL: &str = "https://sentinel.example.com/private/path";
    const SENTINEL_SECRET: &str = "sentinel-secret-value";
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
    insta::assert_json_snapshot!(active);
    insta::assert_json_snapshot!(failed);
}
