//! OAuth grant purging for tools whose credentials changed.
//!
//! A credential write invalidates the tool's previous grant. The obligation is
//! recorded durably before the write and cleared only after the purge
//! succeeds, so a crash leaves a retryable marker rather than a stale grant.

use crate::extensions::ExtensionError;
use crate::extensions::ExtensionKind;

use super::ExtensionManager;

impl ExtensionManager {
    /// Delete a tool's stored OAuth token, scopes, and refresh token so the
    /// next `auth()` call starts a fresh flow.
    ///
    /// No-op when the tool has no capabilities file or no OAuth configuration.
    pub(super) async fn purge_tool_oauth_tokens(&self, name: &str) -> Result<(), ExtensionError> {
        let Some(cap) = self.read_tool_capabilities(name).await? else {
            return Ok(());
        };
        let Some(ref auth_cfg) = cap.auth else {
            return Ok(());
        };
        if auth_cfg.oauth.is_none() {
            // No grant can be stale, so a marker that cannot be cleared is
            // only a future no-op, not a reason to block activation.
            let _ = self.clear_oauth_purge_pending(name).await;
            return Ok(());
        }
        // Re-recording is idempotent; the obligation is normally written
        // before the credential write that made the grant stale.
        self.record_oauth_purge_pending(name).await?;
        let secret_name = &auth_cfg.secret_name;
        let scopes = format!("{secret_name}_scopes");
        let refresh = format!("{secret_name}_refresh_token");
        for target in [secret_name.as_str(), scopes.as_str(), refresh.as_str()] {
            if self.secrets.delete(&self.user_id, target).await.is_err() {
                tracing::warn!(
                    operation = "purge_tool_oauth_tokens",
                    extension = name,
                    "Failed to delete an OAuth grant entry"
                );
                return Err(ExtensionError::Other(
                    "the previous OAuth grant could not be cleared".to_string(),
                ));
            }
        }
        // The grant is gone, but leaving its retry marker behind would make
        // a later endpoint-only submission purge again. Report it so the
        // caller blocks activation and the user retries.
        self.clear_oauth_purge_pending(name).await?;
        Ok(())
    }

    /// Remove a stale grant and its marker before a new grant is stored.
    ///
    /// The next authorization must not inherit the obligation to purge the
    /// previous credential, or a later submission would delete the grant the
    /// user has just approved.
    pub(super) async fn reconcile_grant_before_authorization(
        &self,
        name: &str,
    ) -> Result<(), ExtensionError> {
        if self.oauth_purge_pending(name).await? {
            self.purge_tool_oauth_tokens(name).await?;
        }
        Ok(())
    }

    /// Whether a previous credential write still owes an OAuth grant purge.
    pub(super) async fn oauth_purge_pending(&self, name: &str) -> Result<bool, ExtensionError> {
        self.secrets
            .exists(&self.user_id, &oauth_purge_marker(name))
            .await
            .map_err(|error| {
                tracing::warn!(
                    operation = "oauth_purge_pending",
                    extension = name,
                    error = %error,
                    "Failed to read the OAuth purge marker"
                );
                ExtensionError::Other("the OAuth purge state could not be read".to_string())
            })
    }

    /// Whether the tool has an OAuth grant that a credential write invalidates.
    ///
    /// A failed kind lookup or capabilities read is an error, not "no grant":
    /// the caller must not write a credential without recording the purge.
    pub(super) async fn oauth_grant_configured(&self, name: &str) -> Result<bool, ExtensionError> {
        if !matches!(
            self.determine_installed_kind(name).await?,
            ExtensionKind::WasmTool
        ) {
            return Ok(false);
        }
        let capabilities = self.read_tool_capabilities(name).await?;
        Ok(capabilities
            .and_then(|cap| cap.auth)
            .is_some_and(|auth| auth.oauth.is_some()))
    }

    /// Record that the grant purge must be retried.
    ///
    /// Recording is idempotent so the pre-write obligation and the purge's own
    /// call can both run. The error is returned because a write must not make
    /// a grant stale without a durable record of the purge it owes.
    pub(super) async fn record_oauth_purge_pending(
        &self,
        name: &str,
    ) -> Result<(), ExtensionError> {
        let marker = oauth_purge_marker(name);
        let params = crate::secrets::CreateSecretParams::new(marker.as_str(), "pending")
            .with_provider(name.to_string());
        match self.secrets.create_if_absent(&self.user_id, params).await {
            Ok(_) => Ok(()),
            Err(error) => {
                tracing::warn!(
                    operation = "record_oauth_purge_pending",
                    extension = name,
                    error = %error,
                    "Failed to record the pending OAuth grant purge"
                );
                Err(ExtensionError::Other(
                    "the OAuth grant purge could not be recorded".to_string(),
                ))
            }
        }
    }

    /// Clear a satisfied purge marker.
    async fn clear_oauth_purge_pending(&self, name: &str) -> Result<(), ExtensionError> {
        if self
            .secrets
            .delete(&self.user_id, &oauth_purge_marker(name))
            .await
            .is_err()
        {
            tracing::warn!(
                operation = "clear_oauth_purge_pending",
                extension = name,
                "Failed to clear the OAuth purge marker"
            );
            return Err(ExtensionError::Other(
                "the OAuth grant was cleared but its retry marker remains".to_string(),
            ));
        }
        Ok(())
    }
}

/// Secret name recording an OAuth grant purge that must be retried.
fn oauth_purge_marker(name: &str) -> String {
    format!("{name}_oauth_purge_pending")
}
