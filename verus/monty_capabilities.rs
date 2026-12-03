//! Verify the exact annotated source compiled by monty-capabilities.
//!
//! Cargo uses the ghost-erasing macro from the same Verus revision. This
//! entrypoint retains annotations and checks all functions and lemmas.
use vstd::prelude::*;

include!("../crates/monty-capabilities/src/kernel.rs");

fn main() {}
