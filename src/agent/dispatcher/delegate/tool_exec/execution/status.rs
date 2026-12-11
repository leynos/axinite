//! Status updates for chat tool execution.

use super::*;

/// Send ToolStarted status update.
pub(super) async fn send_tool_started(delegate: &ChatDelegate<'_>, tool_name: &str) {
    let _ = delegate
        .agent
        .channels
        .send_status(
            &delegate.message.channel,
            StatusUpdate::ToolStarted {
                name: tool_name.to_string(),
            },
            &delegate.message.metadata,
        )
        .await;
}

/// Send tool_completed status update.
///
/// The error text is sanitized first. A tool's own message can quote the data
/// it was given — for `exec_code`, that is guest-controlled exception text
/// built from `params`, which may be sensitive — and a status update is a
/// display sink, not a place for a raw value to surface.
/// The payload of one completion status update.
pub(super) struct ToolCompletion<'a> {
    pub(super) name: &'a str,
    pub(super) result: &'a Result<String, Error>,
    pub(super) arguments: &'a serde_json::Value,
    pub(super) sensitive: &'a [&'a str],
}

pub(super) async fn send_tool_completed(
    delegate: &ChatDelegate<'_>,
    completion: ToolCompletion<'_>,
) {
    let ToolCompletion {
        name,
        result,
        arguments,
        sensitive,
    } = completion;
    let sanitized =
        crate::tools::execute::sanitized_status_result(delegate.agent.safety(), name, result);
    let _ = delegate
        .agent
        .channels
        .send_status(
            &delegate.message.channel,
            StatusUpdate::tool_completed_with_sensitive(
                name.to_string(),
                &sanitized,
                arguments,
                sensitive,
            ),
            &delegate.message.metadata,
        )
        .await;
}
