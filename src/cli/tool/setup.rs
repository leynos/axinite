//! Interactive setup helpers for tool-required secrets.

use std::io::Write;
use std::path::PathBuf;

use tokio::fs;

use crate::extensions::manager::normalize_tool_setup;
use crate::extensions::setup::{EndpointField, SecretField, SetupField};
use crate::secrets::CreateSecretParams;
use crate::tools::wasm::CapabilitiesFile;

use super::auth::read_hidden_input;
use super::default_tools_dir;
use super::init_secrets_store;
use super::printing::validate_tool_name;

async fn load_tool_setup(
    tools_dir: &std::path::Path,
    name: &str,
) -> anyhow::Result<(CapabilitiesFile, PathBuf)> {
    let caps_path = tools_dir.join(format!("{name}.capabilities.json"));
    if !fs::try_exists(&caps_path).await? {
        anyhow::bail!(
            "Tool '{}' not found or has no capabilities file at {}",
            name,
            caps_path.display()
        );
    }

    let content = fs::read_to_string(&caps_path).await?;
    let caps = CapabilitiesFile::from_json(&content)
        .map_err(|e| anyhow::anyhow!("Invalid capabilities file: {e}"))?;
    Ok((caps, caps_path))
}

fn print_setup_banner(display_name: &str) {
    let title: String = format!("{display_name} Setup").chars().take(62).collect();
    println!();
    println!("╔════════════════════════════════════════════════════════════════╗");
    println!("║  {:^62}║", title);
    println!("╚════════════════════════════════════════════════════════════════╝");
    println!();
}

fn should_prompt_for_secret_blocking(prompt: &str, already_exists: bool) -> anyhow::Result<bool> {
    if already_exists {
        println!("  ✓ {} (already configured)", prompt);

        print!("    Replace? [y/N]: ");
        std::io::stdout().flush()?;

        let mut input = String::new();
        std::io::stdin().read_line(&mut input)?;
        Ok(input.trim().eq_ignore_ascii_case("y"))
    } else {
        Ok(true)
    }
}

fn prompt_secret_value_blocking(
    prompt: &str,
    optional: bool,
    secret_name: &str,
) -> anyhow::Result<Option<String>> {
    if optional {
        print!("  {} (optional, Enter to skip): ", prompt);
    } else {
        print!("  {}: ", prompt);
    }
    std::io::stdout().flush()?;
    let value = read_hidden_input()?;
    println!();

    if value.is_empty() {
        if optional {
            println!("    Skipped.");
            return Ok(None);
        } else {
            anyhow::bail!("Required secret '{}' cannot be empty.", secret_name);
        }
    }

    Ok(Some(value))
}

async fn should_prompt_for_secret(prompt: &str, already_exists: bool) -> anyhow::Result<bool> {
    let prompt = prompt.to_string();
    tokio::task::spawn_blocking(move || should_prompt_for_secret_blocking(&prompt, already_exists))
        .await
        .map_err(|e| anyhow::anyhow!("interactive prompt task failed: {e}"))?
}

async fn prompt_secret_value(
    prompt: &str,
    optional: bool,
    secret_name: &str,
) -> anyhow::Result<Option<String>> {
    let prompt = prompt.to_string();
    let secret_name = secret_name.to_string();
    tokio::task::spawn_blocking(move || {
        prompt_secret_value_blocking(&prompt, optional, &secret_name)
    })
    .await
    .map_err(|e| anyhow::anyhow!("interactive secret input task failed: {e}"))?
}

/// One secret to request during tool setup.
struct SecretRequest<'a> {
    name: &'a str,
    prompt: &'a str,
    optional: bool,
}

/// Everything one credential write needs.
struct CredentialWrite<'a> {
    store: &'a (dyn crate::secrets::SecretsStore + Send + Sync),
    user_id: &'a str,
    tool_name: &'a str,
    secret: SecretRequest<'a>,
    /// The tool's OAuth grant secret, when writing a credential owes a purge.
    oauth_secret: Option<&'a str>,
}

/// Prompt for one secret, unless the user keeps an existing value or skips it,
/// and save it for `tool_name`. Returns whether a value was saved.
///
/// The purge obligation is recorded before the write. If recording fails the
/// credential is not written, so a saved credential always has durable
/// evidence that its OAuth grant is stale.
async fn prompt_and_save_secret(request: CredentialWrite<'_>) -> anyhow::Result<bool> {
    let secrets_store = request.store;
    let user_id = request.user_id;
    let tool_name = request.tool_name;
    let secret = request.secret;
    let already_exists = secrets_store
        .exists(user_id, secret.name)
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "Failed to check whether secret '{}' exists: {e}",
                secret.name
            )
        })?;

    if !should_prompt_for_secret(secret.prompt, already_exists).await? {
        return Ok(false);
    }
    let Some(value) = prompt_secret_value(secret.prompt, secret.optional, secret.name).await?
    else {
        return Ok(false);
    };

    // Record the obligation first: a credential may only be written once a
    // durable marker says the old grant must be purged.
    super::grant_purge::record_cli_purge_obligation(
        secrets_store,
        user_id,
        tool_name,
        request.oauth_secret,
    )
    .await?;

    let params = CreateSecretParams::new(secret.name, &value).with_provider(tool_name.to_string());
    secrets_store
        .create(user_id, params)
        .await
        .map_err(|e| anyhow::anyhow!("Failed to save secret '{}': {}", secret.name, e))?;

    println!("    ✓ Saved.");
    Ok(true)
}

/// Configure required secrets for a tool via its `setup.required_secrets` schema.
pub(super) async fn setup_tool(
    name: String,
    dir: Option<PathBuf>,
    user_id: String,
) -> anyhow::Result<()> {
    validate_tool_name(&name)?;
    let tools_dir = dir.unwrap_or_else(default_tools_dir);
    let (caps, _caps_path) = load_tool_setup(&tools_dir, &name).await?;
    // A credential change invalidates any existing OAuth grant. Capture the
    // grant's secret name before the setup section is moved out of `caps`.
    let oauth_secret = caps
        .auth
        .as_ref()
        .filter(|auth| auth.oauth.is_some())
        .map(|auth| auth.secret_name.clone());

    let setup = caps.setup.ok_or_else(|| {
        anyhow::anyhow!(
            "Tool '{}' has no setup configuration.\n\
             The tool may not require setup, or setup is not defined.\n\
             Try 'axinite tool auth {}' for OAuth-based authentication.",
            name,
            name
        )
    })?;

    // Route the legacy and typed declarations through the same normalization the
    // runtime uses; reading `required_secrets` directly silently ignored typed
    // `fields` and misreported typed-only manifests as having no setup.
    let (secrets, endpoints) = classify_setup_fields(&setup)
        .map_err(|error| anyhow::anyhow!("Invalid setup schema for '{}': {error}", name))?;
    if secrets.is_empty() && endpoints.is_empty() {
        println!("Tool '{}' has no setup fields.", name);
        return Ok(());
    }

    let display_name = caps
        .auth
        .as_ref()
        .and_then(|auth| auth.display_name.as_deref())
        .unwrap_or(&name);

    let any_saved;
    if !secrets.is_empty() {
        print_setup_banner(display_name);
        let secrets_store = init_secrets_store().await?;
        any_saved = prompt_declared_secrets(DeclaredSecrets {
            secrets: &secrets,
            store: secrets_store.as_ref(),
            user_id: &user_id,
            tool_name: &name,
            oauth_secret: oauth_secret.as_deref(),
        })
        .await?;
        println!();
        if any_saved {
            println!("  ✓ {} credential setup complete!", display_name);
        } else {
            println!("  No changes made.");
        }
    }

    if !endpoints.is_empty() {
        print_endpoint_instructions(&name, &endpoints);
    }
    println!();

    Ok(())
}

/// Split a normalized tool schema into its secret and endpoint declarations.
///
/// Both declaration forms go through `normalize_tool_setup`, so a typed-only
/// manifest is classified exactly like one using legacy `required_secrets`.
fn classify_setup_fields(
    setup: &crate::tools::wasm::ToolSetupSchema,
) -> anyhow::Result<(Vec<SecretField>, Vec<EndpointField>)> {
    let declarations = normalize_tool_setup(&setup.required_secrets, &setup.fields)
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let mut secrets = Vec::new();
    let mut endpoints = Vec::new();
    for field in declarations {
        match field {
            SetupField::Secret(secret) => secrets.push(secret),
            SetupField::Endpoint(endpoint) => endpoints.push(endpoint),
        }
    }
    Ok((secrets, endpoints))
}

/// Tell the user which endpoint declarations the CLI cannot configure.
fn print_endpoint_instructions(name: &str, endpoints: &[EndpointField]) {
    let names: Vec<&str> = endpoints.iter().map(|field| field.name.as_str()).collect();
    println!();
    println!(
        "  Tool '{}' also declares confidential endpoint(s): {}.",
        name,
        names.join(", ")
    );
    println!(
        "  Configure or verify them in the Axinite web UI; the CLI does not manage endpoint bindings."
    );
}

/// Prompt for and store every declared credential, reporting whether any
/// value was written.
struct DeclaredSecrets<'a> {
    secrets: &'a [SecretField],
    store: &'a (dyn crate::secrets::SecretsStore + Send + Sync),
    user_id: &'a str,
    tool_name: &'a str,
    oauth_secret: Option<&'a str>,
}

async fn prompt_declared_secrets(request: DeclaredSecrets<'_>) -> anyhow::Result<bool> {
    super::grant_purge::finish_pending_cli_purge(
        request.store,
        request.user_id,
        request.tool_name,
        request.oauth_secret,
    )
    .await?;
    let mut any_saved = false;
    for secret in request.secrets {
        let prompt = SecretRequest {
            name: secret.name.as_str(),
            prompt: &secret.prompt,
            optional: secret.optional,
        };
        let saved = prompt_and_save_secret(CredentialWrite {
            store: request.store,
            user_id: request.user_id,
            tool_name: request.tool_name,
            secret: prompt,
            oauth_secret: request.oauth_secret,
        })
        .await?;
        any_saved |= saved;
        if saved {
            // Clear the old grant as soon as a credential is written, so a
            // later prompt failure cannot leave it in place.
            super::grant_purge::purge_cli_oauth_grant(
                request.store,
                request.user_id,
                request.tool_name,
                request.oauth_secret,
            )
            .await?;
        }
    }
    Ok(any_saved)
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
