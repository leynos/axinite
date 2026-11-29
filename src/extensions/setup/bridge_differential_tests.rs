//! Differential and mutation-control tests for the planner bridge.
//!
//! Companion to `bridge_tests`, which owns the source-drift record and the
//! finite tag truth table. This module compares the production planner with an
//! independently written reference over every sequence of up to two
//! operations, and shows that deliberate mutations are detectable.

use super::bridge_tests::{
    TruthRow, effect_kind, endpoint_clear, endpoint_field, endpoint_set, secret_field, secret_op,
};
use super::error::SetupError;
use super::model::{EndpointKind, EndpointName, MAX_SETUP_FIELDS, SetupField, SetupOperation};
use super::policy::{SetupPlan, plan_setup};

/// An independently written reference planner.
///
/// Deliberately not a copy of the production loop: it decides each operation's
/// fate from first principles and returns the same effect vocabulary, so a
/// shared mistake in production has to be made twice to pass.
fn reference_plan(
    declarations: &[SetupField],
    operations: &[SetupOperation],
) -> Result<Vec<&'static str>, &'static str> {
    if operations.len() > MAX_SETUP_FIELDS {
        return Err("too_many_operations");
    }
    let mut seen: Vec<String> = Vec::new();
    let mut effects = Vec::new();
    for operation in operations {
        let key = operation_key(operation);
        if seen.contains(&key) {
            return Err("duplicate_operation");
        }
        seen.push(key);

        let declared = declared_for(declarations, operation);
        effects.push(reference_effect(declared, operation)?);
    }
    Ok(effects)
}

/// The identity a duplicate check compares: the field kind and its name.
fn operation_key(operation: &SetupOperation) -> String {
    let (kind, name) = match operation {
        SetupOperation::Secret { name, .. } => ("secret", name.as_str()),
        SetupOperation::EndpointSet { name, .. } | SetupOperation::EndpointClear { name } => {
            ("endpoint", name.as_str())
        }
    };
    format!("{kind}:{name}")
}

/// The declaration an operation names, if the manifest declares that key as
/// the same kind of field.
fn declared_for<'a>(
    declarations: &'a [SetupField],
    operation: &SetupOperation,
) -> Option<&'a SetupField> {
    declarations
        .iter()
        .find(|field| refers_to(field, operation))
}

fn refers_to(field: &SetupField, operation: &SetupOperation) -> bool {
    match (field, operation) {
        (SetupField::Secret(field), SetupOperation::Secret { name, .. }) => field.name == *name,
        (SetupField::Endpoint(field), SetupOperation::EndpointSet { name, .. })
        | (SetupField::Endpoint(field), SetupOperation::EndpointClear { name }) => {
            field.name == *name
        }
        _ => false,
    }
}

/// The effect one operation produces for its declaration, or the category
/// rejecting it.
fn reference_effect(
    declared: Option<&SetupField>,
    operation: &SetupOperation,
) -> Result<&'static str, &'static str> {
    match (declared, operation) {
        (Some(SetupField::Secret(_)), SetupOperation::Secret { value, .. }) => {
            Ok(secret_effect(value))
        }
        (Some(SetupField::Endpoint(_)), SetupOperation::EndpointSet { url, .. }) => {
            endpoint_effect(url)
        }
        (Some(SetupField::Endpoint(_)), SetupOperation::EndpointClear { .. }) => {
            Ok("endpoint-clear")
        }
        (None, _) => Err("undeclared_field"),
        (Some(_), _) => Err("wrong_field_kind"),
    }
}

fn secret_effect(value: &str) -> &'static str {
    if value.trim().is_empty() {
        "secret-keep"
    } else {
        "secret-set"
    }
}

fn endpoint_effect(url: &str) -> Result<&'static str, &'static str> {
    if url.trim().is_empty() {
        return Err("endpoint_empty");
    }
    if !url.starts_with("https://") {
        return Err("endpoint_insecure_scheme");
    }
    Ok("endpoint-set")
}

/// The fixed operation alphabet, re-buildable because `SetupOperation`
/// deliberately does not implement `Clone` (it carries submitted values).
#[derive(Clone, Copy)]
enum OpSpec {
    SecretToken,
    EndpointSet,
    EndpointClear,
}

impl OpSpec {
    fn build(self) -> SetupOperation {
        match self {
            Self::SecretToken => secret_op("token"),
            Self::EndpointSet => endpoint_set("calendar", "https://mail.example.com/"),
            Self::EndpointClear => endpoint_clear("calendar"),
        }
    }
}

const ALPHABET: [OpSpec; 3] = [
    OpSpec::SecretToken,
    OpSpec::EndpointSet,
    OpSpec::EndpointClear,
];

/// The declaration sets the differential runs against: one field of each kind,
/// both, and neither.
fn declaration_sets() -> Vec<Vec<SetupField>> {
    vec![
        vec![secret_field("token", false)],
        vec![endpoint_field("calendar", "caldav", false)],
        vec![
            secret_field("token", false),
            endpoint_field("calendar", "caldav", false),
        ],
        vec![],
    ]
}

/// Every sequence of up to two operations from the alphabet.
fn operation_sequences() -> Vec<Vec<OpSpec>> {
    let mut sequences = vec![Vec::new()];
    sequences.extend(ALPHABET.iter().map(|spec| vec![*spec]));
    for first in ALPHABET {
        for second in ALPHABET {
            sequences.push(vec![first, second]);
        }
    }
    sequences
}

fn operations_of(specs: &[OpSpec]) -> Vec<SetupOperation> {
    specs.iter().map(|spec| spec.build()).collect()
}

/// Compare production and the reference over one declaration set and one
/// operation sequence.
fn assert_agrees(declarations: &[SetupField], specs: &[OpSpec]) {
    let described_operations = operations_of(specs);
    let described = format!("{described_operations:?}");
    let reference = reference_plan(declarations, &described_operations);
    let production = plan_setup(declarations, operations_of(specs));
    check_agreement(declarations, &described, production, reference);
}

/// Assert that production and the reference agree about one attempted plan.
fn check_agreement(
    declarations: &[SetupField],
    described: &str,
    production: Result<SetupPlan, SetupError>,
    reference: Result<Vec<&'static str>, &'static str>,
) {
    match (production, reference) {
        (Ok(plan), Ok(expected)) => {
            let actual: Vec<&str> = plan.effects().iter().map(effect_kind).collect();
            assert_eq!(actual, expected, "decls {declarations:?} ops {described}");
        }
        (Err(error), Err(category)) => assert_eq!(
            error.category(),
            category,
            "decls {declarations:?} ops {described}"
        ),
        (Ok(_), Err(category)) => {
            panic!("production accepted but reference rejects {category}: {described}")
        }
        (Err(error), Ok(_)) => {
            panic!("production rejects ({error:?}) but reference accepts: {described}")
        }
    }
}

/// Every sequence of up to two operations from a three-operation alphabet,
/// against four declaration sets.
#[test]
fn the_production_planner_agrees_with_the_reference() {
    let declaration_sets = declaration_sets();
    let sequences = operation_sequences();
    for declarations in &declaration_sets {
        for specs in &sequences {
            assert_agrees(declarations, specs);
        }
    }
}

/// Mutation control: a planner that misroutes the endpoint case must be
/// rejected by the truth table.
#[test]
fn a_misrouting_planner_is_detected() {
    fn misrouting(effect: &str) -> &str {
        if effect == "endpoint-set" {
            "secret-set"
        } else {
            effect
        }
    }

    let row = TruthRow {
        declarations: vec![endpoint_field("calendar", "caldav", false)],
        operation: endpoint_set("calendar", "https://mail.example.com/"),
        expected: Ok("endpoint-set"),
    };
    let plan = plan_setup(&row.declarations, vec![row.operation]).expect("accepted");
    let mutated = misrouting(effect_kind(&plan.effects()[0]));
    assert_ne!(
        mutated,
        match row.expected {
            Ok(expected) => expected,
            Err(_) => unreachable!("row is accepted"),
        },
        "the mutation must disagree with the table, or the table cannot fail"
    );
}

/// Mutation control: an encoder that drops the scope component collides for
/// distinct scopes, which is what the real scope tests must catch.
#[test]
fn an_encoder_without_scope_is_detected_as_non_injective() {
    use crate::extensions::setup::BindingIdentity;
    use crate::extensions::setup::BindingScope;

    fn mutated(scope: &BindingScope, identity: &BindingIdentity) -> Vec<u8> {
        // Deliberately omits the user component.
        let mut data = Vec::new();
        data.extend_from_slice(scope.extension_name().as_bytes());
        data.extend_from_slice(identity.name.as_str().as_bytes());
        data
    }

    let identity = BindingIdentity {
        name: EndpointName::parse("calendar").expect("valid"),
        kind: EndpointKind::parse("caldav").expect("valid"),
        envelope_version: 1,
        policy_version: 1,
    };
    let alice = BindingScope::new("alice", "ext");
    let bob = BindingScope::new("bob", "ext");

    assert_eq!(
        mutated(&alice, &identity),
        mutated(&bob, &identity),
        "the mutation must collide, proving scope omission is observable"
    );
    assert_ne!(
        identity.associated_data(&alice),
        identity.associated_data(&bob),
        "production must not collide"
    );
}

/// A submission of two different operations for one key is rejected, which is
/// the production side of the model's uniqueness obligation.
#[test]
fn duplicate_keys_are_rejected_by_production() {
    let declarations = vec![
        secret_field("token", false),
        endpoint_field("calendar", "caldav", false),
    ];
    let error = plan_setup(
        &declarations,
        vec![
            endpoint_set("calendar", "https://mail.example.com/"),
            endpoint_clear("calendar"),
        ],
    )
    .expect_err("duplicate");
    assert_eq!(error.category(), "duplicate_operation");
    assert!(matches!(error, SetupError::DuplicateOperation { .. }));
}
