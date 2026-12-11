//! Removing sensitive input values from guest error text.

use super::*;

/// The shortest sensitive value replaced in place.
///
/// A shorter value is a substring of most prose. Replacing it would destroy
/// the message, and skipping it would leak the value the caller marked
/// sensitive, so a request carrying one is answered with [`WITHHELD`] instead.
const MIN_SCRUB_LEN: usize = 4;

/// The bounded message used when a short sensitive value forbids scrubbing.
const WITHHELD: &str = "the guest script failed; details are withheld because \
                        the request contains a sensitive value too short to redact safely";

/// The fixed warning a post-dispatch failure must always carry.
const POST_DISPATCH_WARNING: &str = "a tool callback ran but its result could not be returned";

/// The denial codes a post-dispatch detail may be prefixed with.
const DENIAL_CODES: [&str; 7] = [
    "not_allowed",
    "approval_required",
    "policy_denied",
    "tool_failed",
    "contract_error",
    "recursion_denied",
    "broker_unavailable",
];

/// Split a trusted denial-code prefix from untrusted detail text.
fn split_denial_code(detail: &str) -> (Option<&'static str>, &str) {
    for code in DENIAL_CODES {
        if let Some(rest) = detail
            .strip_prefix(code)
            .and_then(|rest| rest.strip_prefix(": "))
        {
            return (Some(code), rest);
        }
    }
    (None, detail)
}

/// The bounded detail used when a value cannot be scrubbed.
const WITHHELD_DETAIL: &str = "details are withheld because the request contains a sensitive value too short to redact safely";

/// Replace every textual occurrence of a sensitive input value in `message`.
///
/// Overlapping values are redacted as one merged range, so a value contained
/// in or overlapping another cannot leave a suffix behind.
fn scrub(message: &str, sensitive: &[String]) -> String {
    crate::tools::sensitive::redact_overlapping(message, sensitive)
}

/// Whether `sensitive` holds a value too short to replace safely.
fn has_short_fragment(sensitive: &[String]) -> bool {
    sensitive
        .iter()
        .any(|fragment| !fragment.is_empty() && fragment.len() < MIN_SCRUB_LEN)
}

/// The string form of every leaf value in the call's sensitive inputs.
pub(super) fn sensitive_fragments(params: &Value) -> Vec<String> {
    fn collect(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => out.push(text.clone()),
            Value::Array(items) => items.iter().for_each(|item| collect(item, out)),
            Value::Object(map) => map.values().for_each(|item| collect(item, out)),
            Value::Number(number) => out.push(number.to_string()),
            Value::Bool(flag) => out.push(flag.to_string()),
            Value::Null => {}
        }
    }
    let mut out = Vec::new();
    for key in ["params", "state"] {
        if let Some(value) = params.get(key) {
            collect(value, &mut out);
        }
    }
    // Longest first, so a value that contains another is removed whole.
    out.sort_by_key(|fragment| std::cmp::Reverse(fragment.len()));
    out.dedup();
    out
}

/// Scrub one run failure's message, or withhold it when a value is too short.
///
/// A request with a short sensitive value withholds the whole guest message:
/// any partial scrub would either leave the value in place or make the text
/// unusable, and the caller's sensitivity marker outranks diagnostics. A
/// message at the diagnostic ceiling may have been cut inside a sensitive
/// value, so exact replacement cannot be relied on and the message is withheld
/// too. A post-dispatch failure keeps a fixed warning that is added after the
/// untrusted detail is scrubbed, so replacement can never erase it.
pub(super) fn scrub_run_error(error: RunError, sensitive: &[String]) -> ToolError {
    if let RunError::PostDispatchFailure(detail) = error {
        // The denial code is trusted structured metadata; only the detail
        // after it may need withholding. A sensitive value that spans the
        // prefix would be reconstructed by reattaching the code, so the
        // detail is withheld in that case too.
        let (code, body) = split_denial_code(&detail);
        let prefix = code.map(|code| format!("{code}: ")).unwrap_or_default();
        let body = if must_withhold_post_dispatch(&prefix, body, sensitive) {
            WITHHELD_DETAIL.to_string()
        } else {
            scrub(body, sensitive)
        };
        return ToolError::ExecutionFailed(format!("{POST_DISPATCH_WARNING}: {prefix}{body}"));
    }
    let truncated = truncated_error(&error, sensitive);
    let mapped = super::run_error(error);
    if has_short_fragment(sensitive) || truncated {
        withhold(mapped)
    } else {
        scrub_error(mapped, sensitive)
    }
}

/// Whether a post-dispatch detail must be withheld rather than scrubbed.
///
/// The check is made against the message that will actually be returned:
/// reattaching the trusted prefix to the scrubbed body could reconstruct a
/// value that spans the prefix, even when the same value also appears in the
/// body and is scrubbed there.
fn must_withhold_post_dispatch(prefix: &str, body: &str, sensitive: &[String]) -> bool {
    if has_short_fragment(sensitive) {
        return true;
    }
    if truncated(body, sensitive) {
        return true;
    }
    // Check the message that will actually be returned, including the fixed
    // warning: a value can span the warning, the prefix and the detail.
    let scrubbed = scrub(body, sensitive);
    let assembled = format!("{POST_DISPATCH_WARNING}: {prefix}{scrubbed}");
    sensitive
        .iter()
        .any(|value| !value.is_empty() && assembled.contains(value))
}

/// Whether `message` was cut and must be withheld for a sensitive request.
fn truncated(message: &str, sensitive: &[String]) -> bool {
    !sensitive.is_empty() && message.contains(crate::tools::monty::TRUNCATION_MARKER)
}

/// Whether the run error's detail may have been cut inside a sensitive value.
fn truncated_error(error: &RunError, sensitive: &[String]) -> bool {
    if sensitive.is_empty() {
        return false;
    }
    match error {
        RunError::ScriptError(message)
        | RunError::RuntimeCrash(message)
        | RunError::ResourceLimitExceeded(message) => truncated(message, sensitive),
        RunError::ToolDenied(denial) => truncated(&denial.message, sensitive),
        _ => false,
    }
}

/// Replace the sensitive values in a tool error's message.
fn scrub_error(error: ToolError, sensitive: &[String]) -> ToolError {
    match error {
        ToolError::ExecutionFailed(message) => {
            ToolError::ExecutionFailed(scrub(&message, sensitive))
        }
        ToolError::NotAuthorized(message) => ToolError::NotAuthorized(scrub(&message, sensitive)),
        ToolError::InvalidParameters(message) => {
            ToolError::InvalidParameters(scrub(&message, sensitive))
        }
        other => other,
    }
}

/// Replace a message that cannot be scrubbed with its bounded warning.
fn withhold(error: ToolError) -> ToolError {
    let message = WITHHELD.to_string();
    match error {
        ToolError::ExecutionFailed(_) => ToolError::ExecutionFailed(message),
        ToolError::NotAuthorized(_) => ToolError::NotAuthorized(message),
        ToolError::InvalidParameters(_) => ToolError::InvalidParameters(message),
        other => other,
    }
}
