//! Verifier negative controls, run explicitly after installing the pinned prover.
//!
//! Ordinary Cargo gates do not need Verus. The formal CI lane runs this test
//! with `--ignored`; each mutant changes the exact source production compiles.

use std::path::Path;
use std::process::{Command, Output};

const KERNEL: &str = include_str!("../src/kernel.rs");

fn verify(root: &Path, scratch: &Path, source: &str) -> std::io::Result<Output> {
    let proof = scratch.join("proof.rs");
    ambient_fs::write(
        &proof,
        format!("use vstd::prelude::*;\n{source}\nfn main() {{}}\n"),
    )?;
    let quoted_proof = format!(
        "'{}'",
        proof
            .to_str()
            .ok_or_else(|| std::io::Error::other("non-UTF-8 scratch path"))?
            .replace('\'', "'\"'\"'")
    );
    Command::new("make")
        .current_dir(root)
        .arg("--no-print-directory")
        .arg("verus")
        .arg(format!("VERUS_PROOF_FILE={}", proof.display()))
        // The outer Make exports its default proof list through VERUS_FLAGS.
        // Override it too, or this child would verify the unchanged originals.
        .arg(format!("VERUS_FLAGS=--proof-file {quoted_proof}"))
        .output()
}

fn diagnostics(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
#[ignore = "requires installed Verus and Z3; run make test-monty-proof-mutations"]
fn executable_mutations_fail_verification() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scratch = tempfile::Builder::new()
        .prefix("monty proof ' ")
        .tempdir()
        .expect("proof scratch directory");
    let baseline = verify(&root, scratch.path(), KERNEL).expect("run positive proof control");
    assert!(
        baseline.status.success(),
        "positive control: {}",
        diagnostics(&baseline)
    );
    assert!(diagnostics(&baseline).contains("0 errors"));
    let mutations = [
        (
            "widen",
            "if row_is_eligible(row)",
            "if row.0 || row.1 || row.2",
        ),
        (
            "omit-request",
            "if row_is_eligible(row)",
            "if row.0 && row.2",
        ),
        ("wrong-index", "out.push(i);", "out.push(0);"),
        (
            "wrong-bound",
            "while i < rows.len()",
            "while i <= rows.len()",
        ),
        ("no-progress", "i += 1;", "i += 0;"),
        ("always-empty", "if row_is_eligible(row)", "if false"),
        (
            "early-return",
            "let mut i: usize = 0;",
            "return out; let mut i: usize = 0;",
        ),
    ];
    for (name, before, after) in mutations {
        assert_eq!(
            KERNEL.matches(before).count(),
            1,
            "unique mutation anchor: {name}"
        );
        let mutant = KERNEL.replace(before, after);
        let result = verify(&root, scratch.path(), &mutant).expect("run proof mutant");
        let message = diagnostics(&result);
        assert!(
            !result.status.success(),
            "mutant {name} unexpectedly verified"
        );
        // A missing tool, parse error, or unrelated build failure is not a
        // successful negative control: require actual failed obligations.
        let summary = message
            .lines()
            .find(|line| line.starts_with("verification results::"))
            .unwrap_or_else(|| panic!("mutant {name} did not reach verification: {message}"));
        assert!(!summary.ends_with("0 errors"), "mutant {name}: {message}");
        println!("{name}: {summary}");
    }
}
