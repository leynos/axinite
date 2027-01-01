//! Activation after a setup submission.
//!
//! Activation is gated on setup readiness recomputed from the stores. A
//! channel activates only when every required declaration is satisfied, and a
//! tool keeps its OAuth grant unless the submission changed a credential.

use crate::extensions::ExtensionKind;

use super::ExtensionManager;
use super::setup_result::CompletedOutcome;
use super::setup_schema::SetupSnapshot;

/// Outcome of the activation attempt after a completed submission.
pub(super) struct FinishedSetup {
    pub(super) outcome: CompletedOutcome,
    pub(super) activated: bool,
    pub(super) auth_url: Option<String>,
}

impl FinishedSetup {
    /// Nothing was activated because the kind has no activation path.
    fn saved() -> Self {
        Self {
            outcome: CompletedOutcome::Saved,
            activated: false,
            auth_url: None,
        }
    }

    /// Readiness is not satisfied yet.
    fn incomplete() -> Self {
        Self {
            outcome: CompletedOutcome::Incomplete,
            activated: false,
            auth_url: None,
        }
    }
}

impl ExtensionManager {
    /// Run the kind's activation path and report a value-free outcome.
    pub(super) async fn finish_setup(
        &self,
        name: &str,
        snapshot: &SetupSnapshot,
        wrote_secret: bool,
    ) -> FinishedSetup {
        // A written credential has already had its OAuth grant purged by the
        // caller, before any read-back or activation branch. An endpoint-only
        // edit deliberately leaves the grant alone.
        let ready = match self.activation_ready_from(name, snapshot).await {
            Ok(ready) => ready,
            Err(error) => {
                return FinishedSetup {
                    outcome: CompletedOutcome::ReadinessUnknown {
                        error: error.to_string(),
                    },
                    activated: false,
                    auth_url: None,
                };
            }
        };
        if !ready {
            return FinishedSetup::incomplete();
        }
        match self.determine_installed_kind(name).await {
            Ok(ExtensionKind::WasmChannel) => self.activate_channel_after_setup(name).await,
            Ok(ExtensionKind::WasmTool) => self.activate_tool_after_setup(name, wrote_secret).await,
            _ => FinishedSetup::saved(),
        }
    }

    async fn activate_channel_after_setup(&self, name: &str) -> FinishedSetup {
        match self
            .wasm_channel_activation
            .activate_wasm_channel(name)
            .await
        {
            Ok(result) => {
                self.activation_errors.write().await.remove(name);
                self.broadcast_extension_status(name, "active", None).await;
                FinishedSetup {
                    outcome: CompletedOutcome::ChannelActivated {
                        detail: result.message,
                    },
                    activated: true,
                    auth_url: None,
                }
            }
            Err(e) => {
                let error_msg = e.to_string();
                tracing::warn!(
                    channel = name,
                    error = %e,
                    "Saved configuration but hot-activation failed"
                );
                self.activation_errors
                    .write()
                    .await
                    .insert(name.to_string(), error_msg.clone());
                self.broadcast_extension_status(name, "failed", Some(&error_msg))
                    .await;
                FinishedSetup {
                    outcome: CompletedOutcome::ChannelActivationFailed { error: error_msg },
                    activated: false,
                    auth_url: None,
                }
            }
        }
    }

    async fn activate_tool_after_setup(&self, name: &str, wrote_secret: bool) -> FinishedSetup {
        match self.wasm_tool_activation.activate_wasm_tool(name).await {
            Ok(result) => {
                // The grant was already purged when a credential was
                // written. An endpoint-only edit neither cleans the token nor
                // starts a new OAuth flow; a missing token is left for the
                // explicit authenticate action.
                if !wrote_secret {
                    return FinishedSetup {
                        outcome: CompletedOutcome::ToolActivated {
                            detail: result.message,
                        },
                        activated: true,
                        auth_url: None,
                    };
                }
                let (outcome, auth_url) =
                    self.finish_tool_authentication(name, result.message).await;
                FinishedSetup {
                    outcome,
                    activated: true,
                    auth_url,
                }
            }
            Err(e) => {
                tracing::warn!(
                    operation = "activate_tool_after_setup",
                    extension = name,
                    error = %e,
                    "Auto-activation of a tool after setup failed"
                );
                FinishedSetup {
                    outcome: CompletedOutcome::ToolActivationFailed,
                    activated: false,
                    auth_url: None,
                }
            }
        }
    }

    /// Start or check authentication after a successful tool activation.
    ///
    /// A failed authentication keeps the activation result and reports the
    /// failure as its own completion outcome.
    async fn finish_tool_authentication(
        &self,
        name: &str,
        detail: String,
    ) -> (CompletedOutcome, Option<String>) {
        match self.auth_unlocked(name, None).await {
            Ok(auth_result) => {
                let auth_url = auth_result.auth_url().map(String::from);
                if auth_url.is_some() {
                    (CompletedOutcome::ToolAwaitingOAuth, auth_url)
                } else {
                    (CompletedOutcome::ToolActivated { detail }, None)
                }
            }
            Err(error) => (
                CompletedOutcome::ToolActivatedAuthFailed {
                    error: error.to_string(),
                },
                None,
            ),
        }
    }
}

/// Message naming every blocker by declaration, never by value.
pub(super) fn incomplete_message(name: &str, snapshot: &SetupSnapshot) -> String {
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
