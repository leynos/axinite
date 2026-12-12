//! Differential tests for the planner bridge.
//!
//! Companion to `bridge_tests` (source-drift record) and `bridge_truth_table`
//! (exhaustive single-operation tag product). This module compares the
//! production planner with an independently written reference over every
//! sequence of up to two operations from a fixed alphabet that includes blank
//! secrets, invalid URLs, undeclared names, and wrong-kind submissions. It
//! compares the full effect identity — kind plus destination — not just the
//! effect kind, and it includes the empty submission.

use super::bridge_tests::{
    effect_identity, endpoint_clear, endpoint_field, endpoint_set, secret_field, secret_op,
    secret_op_with,
};
use super::error::SetupError;
use super::model::{MAX_SETUP_FIELDS, SetupField, SetupOperation};
use super::policy::{SetupPlan, plan_setup};

/// An independently written reference planner.
///
/// Deliberately not a copy of the production loop: it decides each operation's
/// fate from first principles and returns the same effect vocabulary, so a
/// shared mistake in production has to be made twice to pass.
fn reference_plan(
    declarations: &[SetupField],
    operations: &[SetupOperation],
) -> Result<Vec<String>, &'static str> {
    if operations.len() > MAX_SETUP_FIELDS {
        return Err("too_many_operations");
    }
    // Structural validation covers the whole batch before any value is
    // examined: a later undeclared key rejects the plan ahead of an earlier
    // invalid URL, which is the order C1 requires ("validate the complete
    // submission before effects").
    let mut seen: Vec<String> = Vec::new();
    for operation in operations {
        check_structure(declarations, operation, &mut seen)?;
    }
    operations
        .iter()
        .map(|operation| reference_effect(declared_for(declarations, operation), operation))
        .collect()
}

/// Reject a duplicate, undeclared, or wrong-kind operation.
fn check_structure(
    declarations: &[SetupField],
    operation: &SetupOperation,
    seen: &mut Vec<String>,
) -> Result<(), &'static str> {
    let key = operation_key(operation);
    if seen.contains(&key) {
        return Err("duplicate_operation");
    }
    seen.push(key);
    match declared_for(declarations, operation) {
        None => Err("undeclared_field"),
        Some(field) if !kinds_match(field, operation) => Err("wrong_field_kind"),
        Some(_) => Ok(()),
    }
}

/// Whether the declaration has the kind the operation submits.
fn kinds_match(field: &SetupField, operation: &SetupOperation) -> bool {
    matches!(
        (field, operation),
        (SetupField::Secret(_), SetupOperation::Secret { .. })
            | (
                SetupField::Endpoint(_),
                SetupOperation::EndpointSet { .. } | SetupOperation::EndpointClear { .. }
            )
    )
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

/// The name an operation addresses, regardless of its kind.
fn operation_name(operation: &SetupOperation) -> &str {
    match operation {
        SetupOperation::Secret { name, .. } => name.as_str(),
        SetupOperation::EndpointSet { name, .. } | SetupOperation::EndpointClear { name } => {
            name.as_str()
        }
    }
}

/// The name a declaration addresses, regardless of its kind.
fn declaration_name(field: &SetupField) -> &str {
    match field {
        SetupField::Secret(field) => field.name.as_str(),
        SetupField::Endpoint(field) => field.name.as_str(),
    }
}

/// The declaration matching the operation's name, whatever its kind.
///
/// Looking up by name alone is what lets the reference distinguish a
/// wrong-kind submission from an undeclared one.
fn declared_for<'a>(
    declarations: &'a [SetupField],
    operation: &SetupOperation,
) -> Option<&'a SetupField> {
    declarations
        .iter()
        .find(|field| declaration_name(field) == operation_name(operation))
}

/// The effect one operation produces for its declaration, or the category
/// rejecting it.
fn reference_effect(
    declared: Option<&SetupField>,
    operation: &SetupOperation,
) -> Result<String, &'static str> {
    let name = operation_name(operation);
    match (declared, operation) {
        (Some(SetupField::Secret(_)), SetupOperation::Secret { value, .. }) => {
            Ok(format!("{}:{name}", secret_effect(value)))
        }
        (Some(SetupField::Endpoint(_)), SetupOperation::EndpointSet { url, .. }) => {
            endpoint_effect(url).map(|kind| format!("{kind}:{name}"))
        }
        (Some(SetupField::Endpoint(_)), SetupOperation::EndpointClear { .. }) => {
            Ok(format!("endpoint-clear:{name}"))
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
#[derive(Clone, Copy, Debug)]
enum OpSpec {
    SecretBlank,
    SecretToken,
    SecretOther,
    SetHttps,
    SetInsecure,
    SetBlank,
    ClearCalendar,
    ClearOther,
}

impl OpSpec {
    fn build(self) -> SetupOperation {
        match self {
            Self::SecretBlank => secret_op_with("token", "   "),
            Self::SecretToken => secret_op("token"),
            Self::SecretOther => secret_op("other"),
            Self::SetHttps => endpoint_set("calendar", "https://mail.example.com/"),
            Self::SetInsecure => endpoint_set("calendar", "http://insecure.example.com/"),
            Self::SetBlank => endpoint_set("calendar", "   "),
            Self::ClearCalendar => endpoint_clear("calendar"),
            Self::ClearOther => endpoint_clear("other"),
        }
    }
}

const ALPHABET: [OpSpec; 8] = [
    OpSpec::SecretBlank,
    OpSpec::SecretToken,
    OpSpec::SecretOther,
    OpSpec::SetHttps,
    OpSpec::SetInsecure,
    OpSpec::SetBlank,
    OpSpec::ClearCalendar,
    OpSpec::ClearOther,
];

/// Declaration sets chosen to reach every routing tag: both kinds, a name
/// declared only as the other kind, an optional endpoint, and no declarations.
fn declaration_sets() -> Vec<Vec<SetupField>> {
    vec![
        vec![
            secret_field("token", false),
            endpoint_field("calendar", "caldav", false),
        ],
        vec![secret_field("calendar", false)],
        vec![endpoint_field("token", "caldav", false)],
        vec![
            secret_field("token", false),
            endpoint_field("calendar", "caldav", false),
            endpoint_field("contacts", "carddav", true),
        ],
        vec![],
    ]
}

/// Every sequence of up to two operations from the alphabet, including the
/// empty sequence.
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
    reference: Result<Vec<String>, &'static str>,
) {
    match (production, reference) {
        (Ok(plan), Ok(expected)) => {
            let actual: Vec<String> = plan.effects().iter().map(effect_identity).collect();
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

/// Every sequence of up to two operations from an eight-operation alphabet,
/// against five declaration sets.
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

/// Comparison sensitivity: `check_agreement` must reject a production plan
/// that disagrees with the reference.
///
/// The production and reference are computed from different declaration
/// kinds, so production accepts the endpoint operation while the reference
/// rejects it as a wrong-kind submission. The production-code mutation itself
/// is exercised as a disposable patch and recorded in the ExecPlan.
#[test]
#[should_panic(expected = "production accepted but reference rejects")]
fn the_comparison_detects_a_disagreement() {
    let production_declarations = vec![endpoint_field("calendar", "caldav", false)];
    let reference_declarations = vec![secret_field("calendar", false)];
    let production = plan_setup(
        &production_declarations,
        vec![endpoint_set("calendar", "https://mail.example.com/")],
    );
    let reference = reference_plan(
        &reference_declarations,
        &[endpoint_set("calendar", "https://mail.example.com/")],
    );

    check_agreement(
        &production_declarations,
        "sensitivity",
        production,
        reference,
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
        name: crate::extensions::setup::EndpointName::parse("calendar").expect("valid"),
        kind: crate::extensions::setup::EndpointKind::parse("caldav").expect("valid"),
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
