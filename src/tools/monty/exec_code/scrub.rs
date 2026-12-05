//! Removing sensitive input values from guest error text.

use super::*;

/// Replace every textual occurrence of a sensitive input value in `message`.
///
/// Values shorter than four characters are left alone: removing them would
/// mangle ordinary prose without protecting a meaningful secret.
fn scrub(message: &str, sensitive: &[String]) -> String {
    let mut text = message.to_string();
    for fragment in sensitive {
        if fragment.len() >= 4 {
            text = text.replace(fragment, "[REDACTED]");
        }
    }
    text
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
pub(super) fn scrub_error(error: ToolError, sensitive: &[String]) -> ToolError {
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
