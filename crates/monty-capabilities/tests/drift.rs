//! Same-source bridge contracts, checked with Rust's parser rather than line erasure.
//!
//! Production uses Verus's native ghost-erasing macro from the verifier's exact
//! source revision. These tests close the inclusion/scaffolding gap: neither
//! entrypoint may substitute a mirror or shadow the shared kernel's names.

use std::path::Path;

use pretty_assertions::assert_eq;
use quote::ToTokens;
use rstest::rstest;
use syn::{Item, parse_file};

const PRODUCTION: &str = include_str!("../src/lib.rs");
const KERNEL: &str = include_str!("../src/kernel.rs");
const VERIFIER: &str = include_str!("../../../verus/monty_capabilities.rs");

fn tokens(item: &impl ToTokens) -> String {
    item.to_token_stream().to_string()
}

fn item_tokens(items: &[Item]) -> String {
    items.iter().map(tokens).collect::<Vec<_>>().join(" ")
}

fn check_bridge(production: &str, verifier: &str, kernel: &str) -> Result<(), String> {
    check_production(production)?;
    check_verifier(verifier)?;
    check_kernel(kernel)
}

fn check_verifier(verifier: &str) -> Result<(), String> {
    let expected = parse_file(
        r#"
        use vstd::prelude::*;
        include!("../crates/monty-capabilities/src/kernel.rs");
        fn main() {}
        "#,
    )
    .map_err(|e| e.to_string())?;
    let verifier = parse_file(verifier).map_err(|e| e.to_string())?;
    // File-level documentation is inert, but cfg and other attributes are not.
    if verifier.attrs.iter().any(|a| !a.path().is_ident("doc"))
        || item_tokens(&verifier.items) != item_tokens(&expected.items)
    {
        return Err("Verus entrypoint must verify the entire shared kernel".into());
    }
    Ok(())
}

fn check_production(production: &str) -> Result<(), String> {
    let production = parse_file(production).map_err(|e| e.to_string())?;
    if production.attrs.iter().any(|a| {
        !a.path().is_ident("doc")
            && tokens(a) != "# ! [forbid (unsafe_code)]"
            && tokens(a) != "# ! [deny (missing_docs)]"
    }) {
        return Err("unexpected production crate attribute".into());
    }
    let expected_production = parse_file(
        r#"
        pub const MAX_SELECTED_TOOLS: usize = 64;
        use verus_builtin_macros::verus;
        include!("kernel.rs");
        "#,
    )
    .map_err(|e| e.to_string())?;
    let mut scaffold = Vec::new();
    let mut helpers = 0;
    let mut tests = 0;
    for item in &production.items {
        match item {
            Item::Fn(function) if function.sig.ident == "mask_from_indices" => helpers += 1,
            Item::Mod(module)
                if module.ident == "tests"
                    && module.attrs.iter().any(|a| tokens(a) == "# [cfg (test)]") =>
            {
                tests += 1
            }
            Item::Const(_) | Item::Use(_) | Item::Macro(_) => {
                let mut item = item.clone();
                if let Item::Const(constant) = &mut item {
                    constant.attrs.retain(|a| !a.path().is_ident("doc"));
                }
                scaffold.push(item);
            }
            _ => return Err("unexpected item outside production kernel".into()),
        }
    }
    if helpers != 1
        || tests != 1
        || item_tokens(&scaffold) != item_tokens(&expected_production.items)
    {
        return Err("production must compile the shared kernel without shadowing".into());
    }
    Ok(())
}

fn check_kernel(kernel: &str) -> Result<(), String> {
    let kernel = parse_file(kernel).map_err(|e| e.to_string())?;
    if !kernel.attrs.is_empty() || kernel.items.len() != 1 {
        return Err("kernel must contain exactly one Verus macro".into());
    }
    match &kernel.items[0] {
        Item::Macro(item) if item.attrs.is_empty() && item.mac.path.is_ident("verus") => {
            check_proof_tokens(item.mac.tokens.clone())?;
        }
        _ => return Err("kernel must use the native Verus macro".into()),
    }
    Ok(())
}

/// Reject trust escapes and conditional/macro substitutions in the shared source.
///
/// This does not erase or interpret proof syntax. Verus itself parses and
/// checks that syntax; the guard prevents bypassing its checks in this kernel.
fn check_proof_tokens(tokens: proc_macro2::TokenStream) -> Result<(), String> {
    for token in tokens {
        match token {
            proc_macro2::TokenTree::Group(group) => check_proof_tokens(group.stream())?,
            proc_macro2::TokenTree::Ident(ident)
                if [
                    "assume",
                    "admit",
                    "external",
                    "external_body",
                    "external_fn_specification",
                    "external_type_specification",
                    "external_trait_specification",
                    "trusted",
                    "assume_termination",
                    "axiom",
                    "assume_specification",
                    "cfg",
                    "cfg_attr",
                    "macro_rules",
                    "include",
                ]
                .contains(&ident.to_string().as_str()) =>
            {
                return Err(format!("forbidden proof escape: {ident}"));
            }
            _ => {}
        }
    }
    Ok(())
}

#[test]
fn production_and_verifier_consume_the_same_complete_source() {
    check_bridge(PRODUCTION, VERIFIER, KERNEL).expect("same-source bridge");
}

#[rstest]
#[case("include!(\"kernel.rs\");", "include!(\"mirror.rs\");")]
#[case("use verus_builtin_macros::verus;", "use other::verus;")]
#[case("usize = 64", "usize = 63")]
#[case("include!(\"kernel.rs\");", "include!(\"kernel.rs\"); fn hidden() {}")]
fn production_substitution_is_rejected(#[case] before: &str, #[case] after: &str) {
    assert!(PRODUCTION.contains(before));
    assert!(check_bridge(&PRODUCTION.replace(before, after), VERIFIER, KERNEL).is_err());
}

#[rstest]
#[case("kernel.rs", "mirror.rs")]
#[case("fn main() {}", "fn main() { return; }")]
#[case("use vstd::prelude::*;", "use another::prelude::*;")]
fn verifier_substitution_is_rejected(#[case] before: &str, #[case] after: &str) {
    assert!(VERIFIER.contains(before));
    assert!(check_bridge(PRODUCTION, &VERIFIER.replace(before, after), KERNEL).is_err());
}

#[rstest]
#[case("\nfn hidden() {}")]
#[case("\nverus! {}")]
#[case("\n// KERNEL-BODY: fake\nfn hidden() {}\n// END KERNEL-BODY: fake")]
fn code_outside_shared_macro_is_rejected(#[case] extra: &str) {
    assert!(check_bridge(PRODUCTION, VERIFIER, &format!("{KERNEL}{extra}")).is_err());
}

#[rstest]
#[case("assume(false);")]
#[case("admit();")]
#[case("#[verifier::external_body] fn bypass() {}")]
#[case("#[verifier::assume_termination] fn bypass() {}")]
#[case("#[verifier::trusted] fn bypass() {}")]
#[case("pub assume_specification[other::f]();")]
#[case("#[cfg(not(verus_keep_ghost))] fn hidden() {}")]
fn proof_escape_is_rejected(#[case] escape: &str) {
    let changed = KERNEL.replacen("verus! {", &format!("verus! {{ {escape}"), 1);
    assert!(check_bridge(PRODUCTION, VERIFIER, &changed).is_err());
}

#[test]
fn comments_and_string_tokens_do_not_act_as_markers() {
    let commented = format!("// invariant; KERNEL-BODY: fake; END KERNEL-BODY: fake\n{KERNEL}");
    check_bridge(PRODUCTION, VERIFIER, &commented).expect("comments are inert");
    let literal =
        syn::parse_str::<syn::LitStr>("\"assume external_body\"").expect("string literal");
    check_proof_tokens(literal.to_token_stream()).expect("literal is not a trust escape");
}

#[test]
fn erasure_macro_matches_the_verifier_revision() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest: toml::Value = toml::from_str(include_str!("../Cargo.toml")).expect("manifest");
    let dependency = &manifest["dependencies"]["verus_builtin_macros"];
    assert_eq!(
        dependency["git"].as_str(),
        Some("https://github.com/verus-lang/verus")
    );
    let revision = dependency["rev"].as_str().expect("pinned revision");
    assert_eq!(revision.len(), 40);
    let version = std::fs::read_to_string(root.join("tools/verus/VERSION")).expect("Verus pin");
    let commit = version.trim().rsplit('.').next().expect("commit suffix");
    assert!(commit.len() >= 7 && revision.starts_with(commit));
    let lock: toml::Value =
        toml::from_str(&std::fs::read_to_string(root.join("Cargo.lock")).expect("lockfile"))
            .expect("lock TOML");
    let package = lock["package"]
        .as_array()
        .expect("packages")
        .iter()
        .find(|p| p["name"].as_str() == Some("verus_builtin_macros"))
        .expect("locked erasure macro");
    assert!(
        package["source"]
            .as_str()
            .expect("Git source")
            .ends_with(&format!("#{revision}"))
    );
}
