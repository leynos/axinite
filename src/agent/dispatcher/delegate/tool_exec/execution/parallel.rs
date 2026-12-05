//! Shared helpers for parallel tool execution.

use super::*;

/// The sensitive parameter names of `name`, captured before it runs.
pub(super) async fn sensitive_params_of(tools: &ToolRegistry, name: &str) -> Vec<String> {
    tools.get(name).await.map_or_else(Vec::new, |tool| {
        tool.sensitive_params()
            .iter()
            .map(|parameter| (*parameter).to_string())
            .collect()
    })
}

/// Borrow a captured sensitive-parameter list for a status update.
pub(super) fn sensitive_refs(sensitive: &[String]) -> Vec<&str> {
    sensitive.iter().map(String::as_str).collect()
}
