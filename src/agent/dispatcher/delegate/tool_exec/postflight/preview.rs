//! Preview text with a call's sensitive parameter values removed.

use crate::agent::dispatcher::delegate::ChatDelegate;
use crate::agent::dispatcher::{PREVIEW_MAX_CHARS, truncate_for_preview};

/// Sanitize and truncate a preview, withholding it when the call's sensitive
/// parameter values cannot be safely removed.
pub(super) fn preview_for(
    delegate: &ChatDelegate<'_>,
    tc: &crate::llm::ToolCall,
    text: &str,
) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let sensitive = advertised_sensitive(delegate, &tc.name);
    let names: Vec<&str> = sensitive.iter().map(String::as_str).collect();
    let clean =
        crate::tools::execute::preview_without_sensitive_values(text, &tc.arguments, &names)?;
    let preview = truncate_for_preview(&clean, PREVIEW_MAX_CHARS);
    (!preview.is_empty()).then_some(preview)
}

/// The sensitive parameter names of the implementation advertised for `name`.
fn advertised_sensitive(delegate: &ChatDelegate<'_>, name: &str) -> Vec<String> {
    let tool = delegate
        .advertised_tools
        .lock()
        .ok()
        .and_then(|tools| tools.get(name).cloned());
    tool.as_ref().map_or_else(Vec::new, |tool| {
        tool.sensitive_params()
            .iter()
            .map(|parameter| (*parameter).to_string())
            .collect()
    })
}
