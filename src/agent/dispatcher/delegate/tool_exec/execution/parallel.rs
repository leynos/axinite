//! Shared helpers for parallel tool execution.

/// Borrow a captured sensitive-parameter list for a status update.
pub(super) fn sensitive_refs(sensitive: &[String]) -> Vec<&str> {
    sensitive.iter().map(String::as_str).collect()
}
