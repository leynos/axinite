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

/// Replace every textual occurrence of a sensitive input value in `message`.
fn scrub(message: &str, sensitive: &[String]) -> String {
    let mut text = message.to_string();
    for fragment in sensitive {
        if !fragment.is_empty() {
            text = text.replace(fragment, "[REDACTED]");
        }
    }
    text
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

/// Scrub a tool error's message without changing its class.
///
/// A request with a short sensitive value withholds the whole message: any
/// partial scrub would either leave the value in place or make the text
/// unusable, and the caller's sensitivity marker outranks diagnostics.
pub(super) fn scrub_error(error: ToolError, sensitive: &[String]) -> ToolError {
    match error {
        ToolError::ExecutionFailed(message) => {
            ToolError::ExecutionFailed(scrub_or_withhold(&message, sensitive))
        }
        ToolError::NotAuthorized(message) => {
            ToolError::NotAuthorized(scrub_or_withhold(&message, sensitive))
        }
        ToolError::InvalidParameters(message) => {
            ToolError::InvalidParameters(scrub_or_withhold(&message, sensitive))
        }
        other => other,
    }
}

/// Replace the sensitive values, or withhold the message when one is too short.
fn scrub_or_withhold(message: &str, sensitive: &[String]) -> String {
    if has_short_fragment(sensitive) {
        WITHHELD.to_string()
    } else {
        scrub(message, sensitive)
    }
}
