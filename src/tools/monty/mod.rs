//! Bounded Python execution through the isolated Monty helper.
//!
//! The parent never links the interpreter. It resolves a run's tools into an
//! immutable capability table, starts one helper process per run, and mediates
//! every host callback through the caller's ordinary policy path. See
//! `docs/adrs/adr-0016-monty-execution.md`.
//!
//! Modules:
//!
//! - [`capabilities`] resolves and pins the selected tools.
//! - [`broker`] answers callbacks from the selected table.
//! - [`runner`] supervises the helper process.
//! - [`exec_code`] exposes the public tool.

pub mod broker;
pub mod capabilities;
pub mod exec_code;
pub mod runner;
pub(crate) mod telemetry;

/// Appended when a diagnostic is cut at [`MAX_DIAGNOSTIC_BYTES`].
///
/// The marker makes a cut explicit: `exec_code` withholds a marked message
/// whenever a sensitive input is present, rather than inferring truncation
/// from the message's length. The helper appends the same protocol marker
/// when its own ceiling cuts a message, so a helper-side cut is detected
/// the same way.
pub(crate) const TRUNCATION_MARKER: &str = monty_protocol::TRUNCATION_MARKER;

/// The largest diagnostic text retained from a helper or guest error.
///
/// The runner truncates to this ceiling, so a sensitive value that straddles
/// the cut cannot be matched by exact replacement; `exec_code` withholds such
/// messages instead.
pub(crate) const MAX_DIAGNOSTIC_BYTES: usize = 8 * 1024;

/// Python keywords that cannot be used as a tool or entrypoint name.
///
/// The generated wrapper interpolates names into Python source, so a keyword
/// would produce a syntax error rather than a callable function.
const PYTHON_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

/// Parse a validated `allowed_tools` list.
///
/// This is the one parser for every consumer: the tool's own request, the
/// dispatcher's pre-broker check, and an approval continuation. The value
/// must be an array of unique strings; anything else is refused before
/// authority is built.
///
/// # Errors
///
/// Returns a message naming the malformed shape.
pub fn allowed_tools(value: Option<&serde_json::Value>) -> Result<Vec<String>, String> {
    let array = value
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "allowed_tools must be an array of tool names".to_string())?;
    let mut names = Vec::with_capacity(array.len());
    for entry in array {
        let name = entry
            .as_str()
            .ok_or_else(|| "allowed_tools must contain only strings".to_string())?;
        if names.iter().any(|existing| existing == name) {
            return Err("allowed_tools contains a duplicate name".to_string());
        }
        names.push(name.to_string());
    }
    Ok(names)
}

/// Whether `name` is a non-keyword ASCII Python identifier.
///
/// The subset is deliberately narrower than Python's: identifiers are ASCII,
/// start with a letter or underscore, and continue with alphanumerics or
/// underscores. A name outside this subset is rejected rather than escaped
/// into generated source.
pub fn is_python_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !characters.all(|character| character.is_ascii_alphanumeric() || character == '_') {
        return false;
    }
    !PYTHON_KEYWORDS.contains(&name)
}

#[cfg(test)]
mod tests {
    //! Unit tests for the Monty module wiring.

    use super::*;

    #[test]
    fn allowed_tools_accepts_unique_names() {
        let names = allowed_tools(Some(&serde_json::json!(["alpha", "beta"])))
            .expect("a unique string array is valid");
        assert_eq!(names, vec!["alpha".to_string(), "beta".to_string()]);
    }

    #[test]
    fn allowed_tools_rejects_malformed_values() {
        assert!(allowed_tools(None).is_err());
        assert!(allowed_tools(Some(&serde_json::json!("alpha"))).is_err());
        assert!(allowed_tools(Some(&serde_json::json!(["alpha", 2]))).is_err());
        assert!(allowed_tools(Some(&serde_json::json!(["alpha", "alpha"]))).is_err());
    }

    #[test]
    fn accepts_ordinary_identifiers() {
        for name in ["lookup", "lookup_2", "_private", "A1"] {
            assert!(is_python_identifier(name), "{name} should be accepted");
        }
    }

    #[test]
    fn rejects_keywords_and_non_identifiers() {
        for name in ["class", "None", "2fast", "has-dash", "has.dot", "", "café"] {
            assert!(!is_python_identifier(name), "{name} should be rejected");
        }
    }
}
