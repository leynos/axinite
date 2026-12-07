//! End-to-end diagnostic scrubbing against the real Monty helper.

use super::*;

/// A sentinel that matches none of the leak detector's credential shapes.
const OPAQUE_SENTINEL: &str = "SENTINEL-TOKEN-7f3c9a1e";

/// A guest exception that echoes a sensitive input is scrubbed.
///
/// The value is an ordinary string, so the pattern-based leak detector cannot
/// recognize it; the exact values the call marked sensitive must be removed.
#[tokio::test]
async fn a_guest_error_echoing_an_opaque_sentinel_is_redacted() {
    let Some(helper) = skip_without_helper() else {
        return;
    };
    let ctx = context_with(vec![], &[]).await;

    let error = run_with_inputs(
        &helper,
        &ctx,
        "raise ValueError(params['token'])",
        RunInputs {
            allowed: &[],
            params: json!({"token": OPAQUE_SENTINEL}),
        },
    )
    .await
    .expect_err("the guest raises");

    let message = error.to_string();
    assert!(
        !message.contains(OPAQUE_SENTINEL),
        "the sensitive value must not reach the error: {message}"
    );
    assert!(
        message.contains("[REDACTED]"),
        "the sensitive value should be replaced: {message}"
    );
}

/// A short sensitive value is withheld rather than partially scrubbed.
///
/// Three-character values occur throughout ordinary prose, so replacing them
/// would destroy the message; the tool returns a bounded generic error
/// instead of risking the value.
#[tokio::test]
async fn a_short_sensitive_value_withholds_the_guest_error() {
    let Some(helper) = skip_without_helper() else {
        return;
    };
    let ctx = context_with(vec![], &[]).await;

    let error = run_with_inputs(
        &helper,
        &ctx,
        "raise ValueError(params['token'])",
        RunInputs {
            allowed: &[],
            params: json!({"token": "xQ7"}),
        },
    )
    .await
    .expect_err("the guest raises");

    let message = error.to_string();
    assert!(!message.contains("xQ7"), "the value leaked: {message}");
    assert!(
        !message.contains("ValueError"),
        "the guest text was not withheld: {message}"
    );
    assert!(message.contains("withheld"), "{message}");
}

/// A sensitive value longer than the diagnostic ceiling is withheld.
///
/// The runner truncates a guest error to 8 KiB, so a longer sensitive value
/// can no longer be matched exactly. The tool withholds the message rather
/// than returning the value's prefix.
#[tokio::test]
async fn a_sensitive_value_beyond_the_diagnostic_ceiling_is_withheld() {
    let Some(helper) = skip_without_helper() else {
        return;
    };
    let ctx = context_with(vec![], &[]).await;
    let token = "A".repeat(9_000);

    let error = run_with_inputs(
        &helper,
        &ctx,
        "raise ValueError(params['token'])",
        RunInputs {
            allowed: &[],
            params: json!({"token": token}),
        },
    )
    .await
    .expect_err("the guest raises");

    let message = error.to_string();
    assert!(message.contains("withheld"), "{message}");
    assert!(
        !message.contains("AAAAAAAAAAAAAAAA"),
        "the value's prefix leaked: {message}"
    );
}

/// A helper-side cut inside a sensitive value is withheld.
///
/// The helper's own 8 KiB ceiling must mark its cut: without the marker, a
/// cut at a multibyte boundary can leave a prefix of the caller's value that
/// exact replacement cannot match. `ValueError: ` is 12 bytes, so the 8,173
/// bytes of padding put the token at byte 8,185: `ABCD` occupies 8,185 to
/// 8,189 and the four-byte character beginning at 8,189 straddles the helper
/// ceiling.
#[tokio::test]
async fn a_helper_cut_inside_a_sensitive_value_is_withheld() {
    let Some(helper) = skip_without_helper() else {
        return;
    };
    let ctx = context_with(vec![], &[]).await;
    let padding = "P".repeat(8_173);
    let token = format!("ABCD\u{1d11e}{}", "S".repeat(9_000));
    let code = format!("raise ValueError('{padding}' + params['token'])");

    let error = run_with_inputs(
        &helper,
        &ctx,
        &code,
        RunInputs {
            allowed: &[],
            params: json!({"token": token}),
        },
    )
    .await
    .expect_err("the guest raises");

    let message = error.to_string();
    assert!(
        message.contains("withheld"),
        "the message was not withheld: {message}"
    );
    assert!(
        !message.contains("ABCD"),
        "the value's prefix leaked: {message}"
    );
}

/// Overlapping sensitive values in a guest error are redacted as one range.
///
/// Sequential replacement would redact `ABCDEF-SECRET`, destroy the match for
/// `SECRET-TOKEN`, and leave `TOKEN` visible.
#[tokio::test]
async fn overlapping_sensitive_values_are_redacted_as_one_range() {
    let Some(helper) = skip_without_helper() else {
        return;
    };
    let ctx = context_with(vec![], &[]).await;

    let error = run_with_inputs(
        &helper,
        &ctx,
        "raise ValueError('ABCDEF-SECRET-TOKEN')",
        RunInputs {
            allowed: &[],
            params: json!({
                "first": "ABCDEF-SECRET",
                "second": "SECRET-TOKEN",
            }),
        },
    )
    .await
    .expect_err("the guest raises");

    let message = error.to_string();
    assert!(
        !message.contains("TOKEN"),
        "the overlapping suffix leaked: {message}"
    );
    assert!(!message.contains("SECRET"), "{message}");
    assert!(message.contains("[REDACTED]"), "{message}");
}
