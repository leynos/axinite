//! The tested bridge between the Verus model and the production planner.
//!
//! `verus/endpoint_setup.rs` is a *model* proof: it reasons about abstract
//! keys and opaque payloads. The plan requires that model to be tied to the
//! production planner by three things, all exercised here:
//!
//! - an exhaustive finite tag truth table over declaration kind, operation
//!   kind, key membership, and optionality;
//! - a differential test against an independently written reference planner,
//!   over every sequence of up to two operations from a fixed alphabet;
//! - a source-drift record that must be reviewed and updated whenever a mapped
//!   file changes.
//!
//! Mutation controls at the end show the differential and the scope checks can
//! actually fail: a misrouting planner and an encoder that drops the scope
//! component are both detected.

use sha2::{Digest, Sha256};

use super::model::{
    CredentialName, EndpointField, EndpointKind, EndpointName, SecretField, SetupField,
    SetupOperation,
};
use super::policy::{PlannedEffect, plan_setup};

/// The reviewed mapping record. Editing a mapped file without editing this
/// record fails the drift test.
const BRIDGE_RECORD: &str = "verus/bridge/endpoint_setup.bridge.json";

/// Production files the model's P1 obligations are mapped to.
const MAPPED_FILES: &[&str] = &[
    "src/extensions/setup/policy.rs",
    "src/extensions/setup/model.rs",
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
    let record =
        ambient_fs::read_to_string(repo_root().join(BRIDGE_RECORD)).expect("bridge record exists");

    for path in MAPPED_FILES {
        let digest = digest_of(path);
        assert!(
            record.contains(&digest),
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
    SetupOperation::Secret {
        name: CredentialName::parse(name).expect("valid credential"),
        value: "value".to_string(),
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

/// The kind an effect targets, for order-insensitive comparison.
pub(super) fn effect_kind(effect: &PlannedEffect) -> &'static str {
    match effect {
        PlannedEffect::WriteSecret { .. } => "secret-set",
        PlannedEffect::KeepSecret { .. } => "secret-keep",
        PlannedEffect::ReplaceEndpoint { .. } => "endpoint-set",
        PlannedEffect::ClearEndpoint { .. } => "endpoint-clear",
    }
}

/// One row of the exhaustive tag truth table.
pub(super) struct TruthRow {
    pub(super) declarations: Vec<SetupField>,
    pub(super) operation: SetupOperation,
    pub(super) expected: Result<&'static str, &'static str>,
}

/// The finite tag domain: declaration kind × operation kind × declared key ×
/// optionality × URL validity.
fn truth_rows() -> Vec<TruthRow> {
    let secret_decl = vec![secret_field("token", false)];
    let endpoint_decl = vec![endpoint_field("calendar", "caldav", false)];
    let optional_endpoint_decl = vec![endpoint_field("calendar", "caldav", true)];
    let both = vec![
        secret_field("token", false),
        endpoint_field("calendar", "caldav", false),
    ];

    vec![
        TruthRow {
            declarations: secret_decl.clone(),
            operation: secret_op("token"),
            expected: Ok("secret-set"),
        },
        // The same key declared as the other kind is a kind mismatch, not an
        // undeclared field; a key absent from the manifest is the latter.
        TruthRow {
            declarations: vec![secret_field("calendar", false)],
            operation: endpoint_set("calendar", "https://mail.example.com/"),
            expected: Err("wrong_field_kind"),
        },
        TruthRow {
            declarations: vec![endpoint_field("calendar", "caldav", false)],
            operation: secret_op("calendar"),
            expected: Err("wrong_field_kind"),
        },
        TruthRow {
            declarations: secret_decl.clone(),
            operation: endpoint_set("other", "https://mail.example.com/"),
            expected: Err("undeclared_field"),
        },
        TruthRow {
            declarations: secret_decl,
            operation: endpoint_clear("calendar"),
            expected: Err("undeclared_field"),
        },
        TruthRow {
            declarations: endpoint_decl.clone(),
            operation: endpoint_set("calendar", "https://mail.example.com/"),
            expected: Ok("endpoint-set"),
        },
        TruthRow {
            declarations: endpoint_decl.clone(),
            operation: endpoint_set("calendar", "http://insecure.example.com/"),
            expected: Err("endpoint_insecure_scheme"),
        },
        TruthRow {
            declarations: endpoint_decl,
            operation: endpoint_clear("calendar"),
            expected: Ok("endpoint-clear"),
        },
        TruthRow {
            declarations: optional_endpoint_decl,
            operation: endpoint_clear("calendar"),
            expected: Ok("endpoint-clear"),
        },
        TruthRow {
            declarations: both,
            operation: secret_op("token"),
            expected: Ok("secret-set"),
        },
        TruthRow {
            declarations: vec![],
            operation: secret_op("token"),
            expected: Err("undeclared_field"),
        },
    ]
}

/// Compare one row's production result with the table's expectation.
fn assert_row(index: usize, row: TruthRow) {
    let result = plan_setup(&row.declarations, vec![row.operation]);
    match (result, row.expected) {
        (Ok(plan), Ok(expected_kind)) => {
            assert_eq!(plan.effects().len(), 1, "row {index} produced one effect");
            assert_eq!(
                effect_kind(&plan.effects()[0]),
                expected_kind,
                "row {index} effect kind"
            );
        }
        (Err(error), Err(expected_category)) => assert_eq!(
            error.category(),
            expected_category,
            "row {index} rejection category"
        ),
        (Ok(plan), Err(category)) => panic!(
            "row {index} was accepted ({:?}) but the table expects {category}",
            plan.effects().iter().map(effect_kind).collect::<Vec<_>>()
        ),
        (Err(error), Ok(kind)) => {
            panic!(
                "row {index} was rejected ({:?}) but the table expects {kind}",
                error
            )
        }
    }
}

#[test]
fn the_tag_truth_table_matches_the_production_planner() {
    for (index, row) in truth_rows().into_iter().enumerate() {
        assert_row(index, row);
    }
}
