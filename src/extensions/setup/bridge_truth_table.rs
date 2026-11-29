//! The exhaustive finite tag truth table for the planner bridge.
//!
//! The domain is the Cartesian product of:
//!
//! - declaration relation: absent, same kind and name, other kind and same
//!   name, same kind and other name, other kind and other name;
//! - optionality: required or optional;
//! - operation tag: blank secret, non-blank secret, HTTPS endpoint set,
//!   insecure endpoint set, blank endpoint set, endpoint clear.
//!
//! That is 5 × 2 × 6 = 60 cells. The expectation column is a decision table
//! over the tags, written from contracts C1 and C3; it is not the production
//! planner's loop. Optionality deliberately appears in the product because the
//! planner must route identically for required and optional fields.

use super::bridge_tests::{
    endpoint_clear, endpoint_field, endpoint_set, secret_field, secret_op, secret_op_with,
};
use super::model::{SetupField, SetupOperation};
use super::policy::plan_setup;

/// How the declaration set relates to the submitted operation.
#[derive(Clone, Copy, Debug)]
enum Declaration {
    None,
    SameKindSameName,
    OtherKindSameName,
    SameKindOtherName,
    OtherKindOtherName,
}

/// Whether the declared field is optional.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Optionality {
    Required,
    Optional,
}

/// The finite operation tags: kind, value shape, and URL validity.
#[derive(Clone, Copy, Debug)]
enum OperationTag {
    SecretBlank,
    SecretValue,
    SetHttps,
    SetInsecure,
    SetBlank,
    Clear,
}

const DECLARATIONS: [Declaration; 5] = [
    Declaration::None,
    Declaration::SameKindSameName,
    Declaration::OtherKindSameName,
    Declaration::SameKindOtherName,
    Declaration::OtherKindOtherName,
];

const OPTIONALITIES: [Optionality; 2] = [Optionality::Required, Optionality::Optional];

const OPERATIONS: [OperationTag; 6] = [
    OperationTag::SecretBlank,
    OperationTag::SecretValue,
    OperationTag::SetHttps,
    OperationTag::SetInsecure,
    OperationTag::SetBlank,
    OperationTag::Clear,
];

/// Every tag combination in the product.
const CELLS: usize = DECLARATIONS.len() * OPTIONALITIES.len() * OPERATIONS.len();

fn is_secret_operation(tag: OperationTag) -> bool {
    matches!(tag, OperationTag::SecretBlank | OperationTag::SecretValue)
}

/// The name the operation submits for its kind.
fn operation_name(tag: OperationTag) -> &'static str {
    if is_secret_operation(tag) {
        "token"
    } else {
        "calendar"
    }
}

/// One declaration of the requested kind and name.
fn field(secret: bool, name: &str, optional: bool) -> SetupField {
    if secret {
        secret_field(name, optional)
    } else {
        endpoint_field(name, "caldav", optional)
    }
}

/// Build the declaration set for one relation tag.
fn declarations(relation: Declaration, tag: OperationTag, optional: bool) -> Vec<SetupField> {
    let secret = is_secret_operation(tag);
    match relation {
        Declaration::None => Vec::new(),
        Declaration::SameKindSameName => vec![field(secret, operation_name(tag), optional)],
        Declaration::OtherKindSameName => vec![field(!secret, operation_name(tag), optional)],
        Declaration::SameKindOtherName => vec![field(secret, "other", optional)],
        Declaration::OtherKindOtherName => vec![field(!secret, "other", optional)],
    }
}

/// Build the operation for one tag.
fn operation(tag: OperationTag) -> SetupOperation {
    match tag {
        OperationTag::SecretBlank => secret_op_with("token", "   "),
        OperationTag::SecretValue => secret_op("token"),
        OperationTag::SetHttps => endpoint_set("calendar", "https://mail.example.com/"),
        OperationTag::SetInsecure => endpoint_set("calendar", "http://insecure.example.com/"),
        OperationTag::SetBlank => endpoint_set("calendar", "   "),
        OperationTag::Clear => endpoint_clear("calendar"),
    }
}

/// The C1/C3 decision table over the tags.
fn expected(relation: Declaration, tag: OperationTag) -> Result<&'static str, &'static str> {
    match relation {
        Declaration::None | Declaration::SameKindOtherName | Declaration::OtherKindOtherName => {
            Err("undeclared_field")
        }
        Declaration::OtherKindSameName => Err("wrong_field_kind"),
        Declaration::SameKindSameName => match tag {
            OperationTag::SecretBlank => Ok("secret-keep"),
            OperationTag::SecretValue => Ok("secret-set"),
            OperationTag::SetHttps => Ok("endpoint-set"),
            OperationTag::SetInsecure => Err("endpoint_insecure_scheme"),
            OperationTag::SetBlank => Err("endpoint_empty"),
            OperationTag::Clear => Ok("endpoint-clear"),
        },
    }
}

/// Compare one cell's production result with the table's expectation.
fn assert_cell(relation: Declaration, optional: bool, tag: OperationTag) {
    let declarations = declarations(relation, tag, optional);
    let result = plan_setup(&declarations, vec![operation(tag)]);
    let described = format!("{relation:?} optional={optional} {tag:?}");
    match (result, expected(relation, tag)) {
        (Ok(plan), Ok(expected_kind)) => {
            assert_eq!(plan.effects().len(), 1, "{described} produced one effect");
            assert_eq!(
                super::bridge_tests::effect_identity(&plan.effects()[0]),
                format!("{expected_kind}:{}", operation_name(tag)),
                "{described} effect"
            );
        }
        (Err(error), Err(expected_category)) => assert_eq!(
            error.category(),
            expected_category,
            "{described} rejection category"
        ),
        (Ok(plan), Err(category)) => panic!(
            "{described} was accepted ({:?}) but the table expects {category}",
            plan.effects()
                .iter()
                .map(super::bridge_tests::effect_identity)
                .collect::<Vec<_>>()
        ),
        (Err(error), Ok(kind)) => {
            panic!("{described} was rejected ({error:?}) but the table expects {kind}")
        }
    }
}

#[test]
fn every_tag_combination_matches_the_production_planner() {
    let mut cells = 0;
    for relation in DECLARATIONS {
        for optionality in OPTIONALITIES {
            for tag in OPERATIONS {
                assert_cell(relation, optionality == Optionality::Optional, tag);
                cells += 1;
            }
        }
    }
    assert_eq!(cells, CELLS, "the table must cover the whole tag product");
}
