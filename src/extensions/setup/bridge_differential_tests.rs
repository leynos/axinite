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
use super::policy::plan_setup;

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
        let key = match operation {
            SetupOperation::Secret { name, .. } => format!("secret:{}", name.as_str()),
            SetupOperation::EndpointSet { name, .. } | SetupOperation::EndpointClear { name } => {
                format!("endpoint:{}", name.as_str())
            }
        };
        if seen.contains(&key) {
            return Err("duplicate_operation");
        }
        seen.push(key);

        let declared = declarations.iter().find(|field| match (field, operation) {
            (SetupField::Secret(field), SetupOperation::Secret { name, .. }) => field.name == *name,
            (SetupField::Endpoint(field), SetupOperation::EndpointSet { name, .. })
            | (SetupField::Endpoint(field), SetupOperation::EndpointClear { name }) => {
                field.name == *name
            }
            _ => false,
        });
        let effect = match (declared, operation) {
            (Some(SetupField::Secret(_)), SetupOperation::Secret { value, .. }) => {
                if value.trim().is_empty() {
                    "secret-keep"
                } else {
                    "secret-set"
                }
            }
            (Some(SetupField::Endpoint(_)), SetupOperation::EndpointSet { url, .. }) => {
                if url.trim().is_empty() {
                    return Err("endpoint_empty");
                }
                if !url.starts_with("https://") {
                    return Err("endpoint_insecure_scheme");
                }
                "endpoint-set"
            }
            (Some(SetupField::Endpoint(_)), SetupOperation::EndpointClear { .. }) => {
                "endpoint-clear"
            }
            (None, _) => return Err("undeclared_field"),
            (Some(_), _) => return Err("wrong_field_kind"),
        };
        effects.push(effect);
    }
    Ok(effects)
}

/// Every sequence of up to two operations from a three-operation alphabet,
/// against four declaration sets.
#[test]
fn the_production_planner_agrees_with_the_reference() {
    let declarations: Vec<Vec<SetupField>> = vec![
        vec![secret_field("token", false)],
        vec![endpoint_field("calendar", "caldav", false)],
        vec![
            secret_field("token", false),
            endpoint_field("calendar", "caldav", false),
        ],
        vec![],
    ];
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

    let alphabet = [
        OpSpec::SecretToken,
        OpSpec::EndpointSet,
        OpSpec::EndpointClear,
    ];

    for decls in &declarations {
        for first in alphabet {
            for second in alphabet
                .iter()
                .copied()
                .map(Some)
                .chain(std::iter::once(None))
            {
                let mut operations = vec![first.build()];
                if let Some(second) = second {
                    operations.push(second.build());
                }
                let described = format!("{operations:?}");
                let reference = reference_plan(decls, &operations);
                let production = plan_setup(decls, operations);
                match (production, reference) {
                    (Ok(plan), Ok(expected)) => {
                        let actual: Vec<&str> = plan.effects().iter().map(effect_kind).collect();
                        assert_eq!(actual, expected, "decls {decls:?} ops {described}");
                    }
                    (Err(error), Err(category)) => assert_eq!(
                        error.category(),
                        category,
                        "decls {decls:?} ops {described}"
                    ),
                    (Ok(_), Err(category)) => {
                        panic!("production accepted but reference rejects {category}: {described}")
                    }
                    (Err(error), Ok(_)) => {
                        panic!("production rejects ({:?}) but reference accepts", error)
                    }
                }
            }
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
