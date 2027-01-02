//! Error-scrubbing tests for `exec_code`.

use super::*;

#[test]
fn a_long_sensitive_value_is_replaced_in_the_error() {
    let sensitive = sensitive_fragments(&json!({
        "params": {"token": "SENTINEL-TOKEN-7f3c9a1e"}
    }));
    let error = scrub_run_error(
        RunError::ScriptError("ValueError: SENTINEL-TOKEN-7f3c9a1e".to_string()),
        &sensitive,
    );

    let ToolError::ExecutionFailed(message) = error else {
        panic!("the error class must not change: {error:?}");
    };
    assert!(!message.contains("SENTINEL"), "{message}");
    assert!(message.contains("[REDACTED]"), "{message}");
    assert!(message.contains("ValueError"), "{message}");
}

#[test]
fn a_short_sensitive_value_withholds_the_error_text() {
    let sensitive = sensitive_fragments(&json!({"params": {"token": "xQ7"}}));
    let error = scrub_run_error(
        RunError::ScriptError("ValueError: xQ7".to_string()),
        &sensitive,
    );

    let ToolError::ExecutionFailed(message) = error else {
        panic!("the error class must not change: {error:?}");
    };
    assert!(!message.contains("xQ7"), "{message}");
    assert!(!message.contains("ValueError"), "{message}");
    assert!(message.contains("withheld"), "{message}");
}

#[test]
fn a_post_dispatch_failure_keeps_its_warning_when_withholding() {
    let sensitive = sensitive_fragments(&json!({"params": {"count": 42}}));
    let error = scrub_run_error(
        RunError::PostDispatchFailure("the result exceeded the frame limit".to_string()),
        &sensitive,
    );

    let ToolError::ExecutionFailed(message) = error else {
        panic!("the error class must not change: {error:?}");
    };
    assert!(
        message.contains("tool callback ran"),
        "the post-dispatch warning must survive withholding: {message}"
    );
    assert!(message.contains("withheld"), "{message}");
    assert!(!message.contains("exceeded the frame limit"), "{message}");
}

#[test]
fn a_diagnostic_truncated_inside_a_sensitive_value_is_withheld() {
    let sensitive = vec!["A".repeat(crate::tools::monty::MAX_DIAGNOSTIC_BYTES + 1)];
    let cut = format!(
        "{}{}",
        "A".repeat(crate::tools::monty::MAX_DIAGNOSTIC_BYTES),
        crate::tools::monty::TRUNCATION_MARKER
    );
    let error = scrub_run_error(RunError::ScriptError(cut), &sensitive);

    let ToolError::ExecutionFailed(message) = error else {
        panic!("the error class must not change: {error:?}");
    };
    assert!(message.contains("withheld"), "{message}");
    assert!(
        !message.contains("AAAAAAAAAAAAAAAA"),
        "the truncated value leaked: {message}"
    );
}

#[test]
fn a_sensitive_value_cannot_replace_the_post_dispatch_warning() {
    let sensitive = vec!["a tool callback ran but its result could not be returned".to_string()];
    let error = scrub_run_error(
        RunError::PostDispatchFailure("the result exceeded the frame limit".to_string()),
        &sensitive,
    );

    let ToolError::ExecutionFailed(message) = error else {
        panic!("the error class must not change: {error:?}");
    };
    assert!(
        message.contains("a tool callback ran but its result could not be returned"),
        "the fixed warning must survive: {message}"
    );
    assert!(!message.contains("[REDACTED]: "), "{message}");
}

/// Withholding a post-dispatch detail keeps its trusted denial code.
///
/// A short sensitive value forbids scrubbing the detail, but the code is
/// structured metadata and must survive so callers can distinguish failures.
#[test]
fn a_short_sensitive_value_keeps_the_denial_code() {
    let error = RunError::PostDispatchFailure("tool_failed: secret detail".to_string());

    let mapped = scrub_run_error(error, &["42".to_string()]);
    let message = mapped.to_string();

    assert!(message.contains("tool_failed"), "{message}");
    assert!(
        message.contains("a tool callback ran but its result could not be returned"),
        "{message}"
    );
    assert!(!message.contains("secret detail"), "{message}");
}

/// A sensitive value spanning the denial prefix is withheld, not rebuilt.
///
/// Reattaching the trusted code to the scrubbed detail would reconstruct a
/// value such as `tool_failed: S3CR3T`, so the detail is withheld.
#[test]
fn a_sensitive_value_spanning_the_denial_prefix_is_withheld() {
    let error = RunError::PostDispatchFailure("tool_failed: S3CR3T".to_string());

    let mapped = scrub_run_error(error, &["tool_failed: S3CR3T".to_string()]);
    let message = mapped.to_string();

    assert!(message.contains("tool_failed"), "{message}");
    assert!(message.contains("withheld"), "{message}");
    assert!(!message.contains("S3CR3T"), "{message}");
}

/// A value that spans the prefix and repeats in the body is withheld.
///
/// Scrubbing the body occurrence and reattaching the code would reconstruct
/// the first occurrence, so the whole detail is withheld.
#[test]
fn a_value_spanning_and_repeating_in_the_body_is_withheld() {
    let error =
        RunError::PostDispatchFailure("tool_failed: S3CR3T tool_failed: S3CR3T".to_string());

    let mapped = scrub_run_error(error, &["tool_failed: S3CR3T".to_string()]);
    let message = mapped.to_string();

    assert!(message.contains("tool_failed"), "{message}");
    assert!(message.contains("withheld"), "{message}");
    assert!(!message.contains("S3CR3T"), "{message}");
}

/// A value spanning the fixed warning and the detail is withheld.
///
/// The assembled message, including the fixed effect warning, can
/// reconstruct a sensitive value even when the prefix and body alone do not.
#[test]
fn a_value_spanning_the_warning_boundary_is_withheld() {
    let error = RunError::PostDispatchFailure("tool_failed: S3CR3T".to_string());
    let sensitive = vec!["returned: tool_failed: S3CR3T".to_string()];

    let mapped = scrub_run_error(error, &sensitive);
    let message = mapped.to_string();

    assert!(
        message.contains("a tool callback ran but its result could not be returned"),
        "{message}"
    );
    assert!(message.contains("tool_failed"), "{message}");
    assert!(message.contains("withheld"), "{message}");
    assert!(
        !message.contains("returned: tool_failed: S3CR3T"),
        "{message}"
    );
}
