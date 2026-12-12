//! User-facing setup messages for the web transport.
//!
//! The manager reports value-free outcome kinds; this module turns them into
//! the sentences returned to clients, so no domain type owns presentation.

use crate::extensions::{
    CompletedOutcome, ExtensionError, SetupApplication, SetupOutcomeKind, SetupSnapshot,
};

/// Render the transport-facing message for one application.
///
/// # Parameters
///
/// - `name` is the extension being configured.
/// - `application` is the settled submission whose outcome is rendered.
///
/// # Returns
///
/// A value-free sentence suitable for the response and the SSE event.
pub(super) fn setup_message(name: &str, application: &SetupApplication) -> String {
    match application.kind() {
        SetupOutcomeKind::StateUnknown => format!(
            concat!(
                "Configuration partially saved for '{name}', but the stored state ",
                "could not be read back; reload to check it."
            ),
            name = name
        ),
        SetupOutcomeKind::Partial => format!(
            concat!(
                "Configuration partially saved for '{name}'. Some fields were not ",
                "acknowledged; check them before retrying."
            ),
            name = name
        ),
        SetupOutcomeKind::GrantCleanupFailed { error } => {
            format!("Configuration saved for '{name}', but {error}; retry before authenticating.")
        }
        SetupOutcomeKind::Completed => completed_message(name, application),
    }
}

/// Render the transport-facing message for a completed submission.
///
/// # Parameters
///
/// - `name` is the extension being configured.
/// - `application` is a completed submission with a value-free outcome.
///
/// # Returns
///
/// A value-free sentence describing the activation result.
fn completed_message(name: &str, application: &SetupApplication) -> String {
    match application.completed_outcome() {
        Some(CompletedOutcome::ReadinessUnknown { error }) => format!(
            concat!(
                "Configuration saved for '{name}', but setup state could not be ",
                "verified: {error}"
            ),
            name = name,
            error = error
        ),
        Some(CompletedOutcome::Incomplete) => incomplete_message(name, application.snapshot()),
        Some(CompletedOutcome::ChannelActivated { detail }) => {
            format!("Configuration saved and channel '{name}' activated. {detail}")
        }
        Some(CompletedOutcome::ChannelActivationFailed { error }) => {
            format!("Configuration saved for '{name}'. Activation failed: {error}")
        }
        Some(CompletedOutcome::ToolActivated { detail }) => {
            format!("Configuration saved and tool '{name}' activated. {detail}")
        }
        Some(CompletedOutcome::ToolActivatedAuthFailed { error }) => format!(
            concat!(
                "Configuration saved and tool '{name}' activated, but authentication ",
                "failed: {error}. Retry authentication."
            ),
            name = name,
            error = error
        ),
        Some(CompletedOutcome::ToolAwaitingOAuth) => format!(
            "Configuration saved and tool '{name}' activated. Complete OAuth in your browser."
        ),
        Some(CompletedOutcome::ToolActivationFailed | CompletedOutcome::Saved) | None => {
            format!("Configuration saved for '{name}'.")
        }
    }
}

/// Message naming every blocker by declaration, never by value.
fn incomplete_message(name: &str, snapshot: &SetupSnapshot) -> String {
    let blockers: Vec<String> = snapshot
        .blockers()
        .iter()
        .map(|blocker| format!("{} ({})", blocker.field(), blocker.reason().as_str()))
        .collect();
    if blockers.is_empty() {
        return format!("Configuration saved for '{name}', but setup is not ready.");
    }
    format!(
        "Configuration saved for '{}', but setup is incomplete: {}",
        name,
        blockers.join(", ")
    )
}

/// Stable category for a rejected or failed submission.
///
/// # Parameters
///
/// - `error` is the failure returned by the setup command.
///
/// # Returns
///
/// The planner or provider category, or `internal_error` for any other
/// failure.
pub(super) fn rejection_category(error: &ExtensionError) -> &'static str {
    match error {
        ExtensionError::SetupRejected { category, .. } => category,
        // Every failed submission carries a stable category, so a client can
        // distinguish an internal failure from a planner rejection.
        _ => "internal_error",
    }
}

/// Value-free message for a rejected or failed submission.
///
/// # Parameters
///
/// - `name` is the extension being configured.
/// - `error` is the failure returned by the setup command.
///
/// # Returns
///
/// A sentence that names the category but never a submitted value.
pub(super) fn rejection_message(name: &str, error: &ExtensionError) -> String {
    match error {
        ExtensionError::SetupRejected {
            category: crate::extensions::setup::TOKEN_REJECTED_CATEGORY,
            ..
        } => "Setup rejected: the provider rejected the submitted credential".to_string(),
        ExtensionError::SetupRejected { category, .. } => format!("Setup rejected: {category}"),
        other => {
            tracing::warn!(
                extension = name,
                error = %other,
                "Extension setup submission failed"
            );
            format!("Failed to save setup for '{name}'")
        }
    }
}

#[cfg(test)]
mod tests {
    //! Value-free message tests for the setup transport.

    use super::{rejection_message, setup_message};
    use crate::extensions::setup::TOKEN_REJECTED_CATEGORY;
    use crate::extensions::{ExtensionError, SetupApplication, SetupSnapshot};

    #[test]
    fn a_partial_submission_names_the_extension() {
        let application = SetupApplication::partial(Vec::new(), SetupSnapshot::unknown(), false);
        assert_eq!(
            setup_message("jmap", &application),
            "Configuration partially saved for 'jmap'. Some fields were not \
             acknowledged; check them before retrying."
        );
    }

    #[test]
    fn a_state_unknown_submission_names_the_extension() {
        let application = SetupApplication::state_unknown(Vec::new(), false, "store".to_string());
        assert_eq!(
            setup_message("jmap", &application),
            "Configuration partially saved for 'jmap', but the stored state \
             could not be read back; reload to check it."
        );
    }

    #[test]
    fn the_token_rejection_message_is_value_free() {
        let error = ExtensionError::SetupRejected {
            category: TOKEN_REJECTED_CATEGORY,
            field: Some("sentinel-secret".to_string()),
        };
        let message = rejection_message("jmap", &error);
        assert_eq!(
            message,
            "Setup rejected: the provider rejected the submitted credential"
        );
        assert!(!message.contains("sentinel"));
    }

    #[test]
    fn a_generic_rejection_names_only_the_category() {
        let error = ExtensionError::SetupRejected {
            category: "undeclared_field",
            field: Some("sentinel-secret".to_string()),
        };
        let message = rejection_message("jmap", &error);
        assert_eq!(message, "Setup rejected: undeclared_field");
        assert!(!message.contains("sentinel"));
    }
}
