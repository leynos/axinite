//! The tested bridge between the Verus model and the production planner.
//!
//! `verus/endpoint_setup.rs` is a *model* proof: it reasons about abstract
//! keys and opaque payloads. The plan requires that model to be tied to the
//! production planner by an exhaustive finite tag truth table
//! (`bridge_truth_table`), generated differential tests
//! (`bridge_differential_tests`), and a source-drift record that must be
//! reviewed and updated whenever a mapped file changes.
//!
//! This module owns the drift record and the fixture builders the other two
//! use.

use sha2::{Digest, Sha256};

use super::model::{
    CredentialName, EndpointField, EndpointKind, EndpointName, SecretField, SetupField,
    SetupOperation,
};
use super::policy::PlannedEffect;

/// The reviewed mapping record. Editing a mapped file without editing this
/// record fails the drift test.
const BRIDGE_RECORD: &str = "verus/bridge/endpoint_setup.bridge.json";

/// Production files the model's P1–P3 obligations are mapped to.
///
/// P1 is the planner and model. P2 is the binding service's replace/clear.
/// P3 is the manager's snapshot and combined readiness path.
const MAPPED_FILES: &[&str] = &[
    "src/extensions/setup/policy.rs",
    "src/extensions/setup/model.rs",
    "src/extensions/setup/service.rs",
    "src/extensions/manager/setup_schema.rs",
    "src/extensions/manager/setup_state.rs",
    "src/extensions/manager/channel_readiness.rs",
    "verus/endpoint_setup.rs",
];

fn repo_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn digest_of(path: &str) -> String {
    let bytes = ambient_fs::read(repo_root().join(path)).expect("mapped file is readable");
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The drift check: every mapped file's digest appears in the reviewed record.
///
/// This fails closed. A changed mapped file without a record update is a
/// review failure, not a reminder, and a refreshed digest alone is not
/// refinement evidence — the record also names the mapping each digest
/// belongs to.
#[test]
fn mapped_sources_match_the_reviewed_bridge_record() {
    let record_text =
        ambient_fs::read_to_string(repo_root().join(BRIDGE_RECORD)).expect("bridge record exists");
    let record: serde_json::Value =
        serde_json::from_str(&record_text).expect("bridge record is valid JSON");
    let mapped = record["mapped_files"]
        .as_object()
        .expect("bridge record has mapped_files");

    for path in MAPPED_FILES {
        let digest = digest_of(path);
        assert_eq!(
            mapped.get(*path).and_then(|value| value.as_str()),
            Some(digest.as_str()),
            "mapped file {path} changed without updating {BRIDGE_RECORD}; \
             review the representation mapping in verus/README.md, update the \
             record, and re-run the proof"
        );
    }
}

pub(super) fn secret_field(name: &str, optional: bool) -> SetupField {
    SetupField::Secret(SecretField {
        name: CredentialName::parse(name).expect("valid credential"),
        prompt: "Secret".to_string(),
        optional,
        auto_generate: false,
    })
}

pub(super) fn endpoint_field(name: &str, kind: &str, optional: bool) -> SetupField {
    SetupField::Endpoint(EndpointField {
        name: EndpointName::parse(name).expect("valid endpoint"),
        kind: EndpointKind::parse(kind).expect("valid kind"),
        prompt: "Endpoint".to_string(),
        optional,
    })
}

pub(super) fn secret_op(name: &str) -> SetupOperation {
    secret_op_with(name, "value")
}

pub(super) fn secret_op_with(name: &str, value: &str) -> SetupOperation {
    SetupOperation::Secret {
        name: CredentialName::parse(name).expect("valid credential"),
        value: value.to_string(),
    }
}

pub(super) fn endpoint_set(name: &str, url: &str) -> SetupOperation {
    SetupOperation::EndpointSet {
        name: EndpointName::parse(name).expect("valid endpoint"),
        url: url.to_string(),
    }
}

pub(super) fn endpoint_clear(name: &str) -> SetupOperation {
    SetupOperation::EndpointClear {
        name: EndpointName::parse(name).expect("valid endpoint"),
    }
}

/// The kind an effect produces, independent of its destination.
pub(super) fn effect_kind(effect: &PlannedEffect) -> &'static str {
    match effect {
        PlannedEffect::WriteSecret { .. } => "secret-set",
        PlannedEffect::KeepSecret { .. } => "secret-keep",
        PlannedEffect::ReplaceEndpoint { .. } => "endpoint-set",
        PlannedEffect::ClearEndpoint { .. } => "endpoint-clear",
    }
}

/// The effect kind plus the exact destination it addresses.
///
/// The differential compares this, not just the kind, so a planner that
/// writes the right kind to the wrong field is caught.
pub(super) fn effect_identity(effect: &PlannedEffect) -> String {
    let kind = effect_kind(effect);
    match effect {
        PlannedEffect::WriteSecret { name, .. } | PlannedEffect::KeepSecret { name } => {
            format!("{kind}:{}", name.as_str())
        }
        PlannedEffect::ReplaceEndpoint { name, .. } | PlannedEffect::ClearEndpoint { name } => {
            format!("{kind}:{}", name.as_str())
        }
    }
}
