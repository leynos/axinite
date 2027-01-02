//! OAuth grant purges owed by the CLI setup flow.
//!
//! The manager path purges a tool's OAuth grant when a setup submission
//! changes a credential. The CLI writes secrets directly, so it performs the
//! same cleanup here, durably, using the manager's
//! `{extension}_oauth_purge_pending` marker convention.

/// Marker recording an OAuth grant purge the CLI still owes.
///
/// It uses the manager's `{extension}_oauth_purge_pending` convention, so the
/// two setup entry points agree about which grants are stale, and declared
/// credential names are already rejected for that suffix.
fn cli_purge_marker(tool_name: &str) -> String {
    format!("{tool_name}_oauth_purge_pending")
}

/// Record that a credential write owes a grant purge.
///
/// This runs before the credential is written. A marker that cannot be
/// recorded must abort the submission: writing a credential without a durable
/// obligation would let a later activation keep using the old grant, and a
/// rerun would have no way to learn that a purge is owed.
pub(super) async fn record_cli_purge_obligation(
    store: &(dyn crate::secrets::SecretsStore + Send + Sync),
    user_id: &str,
    tool_name: &str,
    oauth_secret: Option<&str>,
) -> anyhow::Result<()> {
    if oauth_secret.is_none() {
        return Ok(());
    }
    let marker = cli_purge_marker(tool_name);
    store
        .create_if_absent(
            user_id,
            crate::secrets::CreateSecretParams::new(marker.as_str(), "pending")
                .with_provider(tool_name.to_string()),
        )
        .await
        .map(|_| ())
        .map_err(|error| {
            anyhow::anyhow!(
                "The pending OAuth grant purge for '{tool_name}' could not be \
                 recorded, so the credential was not saved: {error}"
            )
        })
}

/// Clear a tool's previous OAuth grant after the CLI changed a credential.
///
/// The manager path purges the grant before activating; the CLI writes
/// secrets directly, so it must perform the same cleanup or a later
/// activation can keep using a token issued for the old credential.
///
/// The obligation marker is recorded by
/// [`record_cli_purge_obligation`] before the credential write, so an
/// interrupted run leaves durable evidence even when the purge itself never
/// starts. The marker is cleared only after every delete succeeds.
pub(super) async fn purge_cli_oauth_grant(
    store: &(dyn crate::secrets::SecretsStore + Send + Sync),
    user_id: &str,
    tool_name: &str,
    oauth_secret: Option<&str>,
) -> anyhow::Result<()> {
    let Some(secret_name) = oauth_secret else {
        return Ok(());
    };
    record_cli_purge_obligation(store, user_id, tool_name, oauth_secret).await?;
    let marker = cli_purge_marker(tool_name);
    let scopes = format!("{secret_name}_scopes");
    let refresh = format!("{secret_name}_refresh_token");
    let mut failures = Vec::new();
    // Delete the refresh token and scopes before the main token, and attempt
    // every deletion even after a failure: a leftover refresh token or scope
    // set is the stale-grant risk.
    for target in [refresh.as_str(), scopes.as_str(), secret_name] {
        if let Err(error) = store.delete(user_id, target).await {
            failures.push(format!("{target}: {error}"));
        }
    }
    if failures.is_empty() {
        store.delete(user_id, &marker).await.map_err(|error| {
            anyhow::anyhow!(
                "The OAuth grant for '{tool_name}' was cleared, but its pending \
                 marker could not be removed: {error}"
            )
        })?;
        return Ok(());
    }
    anyhow::bail!(
        "The new credential was saved, but the previous OAuth grant for '{}' \
         could not be fully cleared ({}); rerun 'axinite tool setup {}' to \
         retry the purge.",
        tool_name,
        failures.join("; "),
        tool_name
    )
}

/// Finish an OAuth grant purge a previous invocation recorded but did not
/// complete.
///
/// Called before any prompt, so a rerun retries the purge even when the user
/// replaces no credential and the prompt loop saves nothing.
pub(super) async fn finish_pending_cli_purge(
    store: &(dyn crate::secrets::SecretsStore + Send + Sync),
    user_id: &str,
    tool_name: &str,
    oauth_secret: Option<&str>,
) -> anyhow::Result<()> {
    let Some(secret_name) = oauth_secret else {
        return Ok(());
    };
    let pending = store
        .exists(user_id, &cli_purge_marker(tool_name))
        .await
        .map_err(|error| {
            anyhow::anyhow!(
                "Failed to check for a pending OAuth grant purge for '{tool_name}': {error}"
            )
        })?;
    if !pending {
        return Ok(());
    }
    purge_cli_oauth_grant(store, user_id, tool_name, Some(secret_name)).await
}
