//! Auto-generation of channel-declared secrets.
//!
//! Channels may declare a secret that the host generates when the user leaves
//! it blank. Generation preserves the manifest's byte length and runs only for
//! secrets that are still absent after the submission's own writes.

use rand::RngCore;
use rand::rngs::OsRng;

use crate::extensions::setup::{CredentialName, FieldKey};
use crate::secrets::CreateSecretParams;

use super::ExtensionManager;
use super::setup_apply::FieldOutcome;
use super::setup_effects::Execution;

/// Upper bound on a manifest-declared generated-secret length.
///
/// The schema's `usize` is otherwise unconstrained, so a hostile or mistaken
/// manifest could ask for a multi-gigabyte allocation. The same constant
/// bounds the CLI channel wizard, so both entry points agree.
const MAX_GENERATED_SECRET_BYTES: usize = crate::channels::wasm::MAX_AUTO_GENERATE_SECRET_BYTES;

impl ExtensionManager {
    /// Generate channel-defined secrets that are still absent.
    pub(super) async fn auto_generate_missing(&self, name: &str, execution: &mut Execution) {
        let Ok(Some(cap_file)) = self.load_channel_capabilities(name).await else {
            return;
        };
        let Ok(snapshot) = self.setup_snapshot(name).await else {
            return;
        };
        for secret_def in &cap_file.setup.required_secrets {
            let Some((field, length)) = auto_generated_secret(secret_def, &snapshot, name) else {
                continue;
            };
            if execution.stopped {
                return;
            }
            let generated = GeneratedSecret {
                name: &field,
                length,
            };
            self.generate_secret(name, &generated, execution).await;
        }
    }

    async fn generate_secret(
        &self,
        provider: &str,
        field: &GeneratedSecret<'_>,
        execution: &mut Execution,
    ) {
        let name = field.name;
        let value = random_hex(field.length);
        let params =
            CreateSecretParams::new(name.as_str(), &value).with_provider(provider.to_string());
        // A conditional write keeps a concurrent explicit submission: if a value
        // appeared after the snapshot, the generated one must not overwrite it.
        let outcome = match self.secrets.create_if_absent(&self.user_id, params).await {
            Ok(Some(_)) => {
                tracing::info!(
                    "Auto-generated secret '{}' for channel '{}'",
                    name.as_str(),
                    provider
                );
                FieldOutcome::Stored
            }
            Ok(None) => FieldOutcome::Kept,
            Err(error) => {
                tracing::warn!(
                    channel = provider,
                    error = %error,
                    "Failed to auto-generate a channel secret"
                );
                FieldOutcome::Indeterminate
            }
        };
        execution.record(FieldKey::Secret(name.clone()), outcome);
    }
}

/// One auto-generated secret and the manifest's declared byte length.
struct GeneratedSecret<'a> {
    name: &'a CredentialName,
    length: usize,
}

/// The credential a manifest asks the host to generate, when it is still
/// absent and its declared length is usable.
fn auto_generated_secret(
    secret_def: &crate::channels::wasm::SecretSetupSchema,
    snapshot: &super::setup_schema::SetupSnapshot,
    channel: &str,
) -> Option<(CredentialName, usize)> {
    let auto = secret_def.auto_generate.as_ref()?;
    if !valid_generated_length(auto.length) {
        tracing::warn!(
            channel = channel,
            declared = auto.length,
            max = MAX_GENERATED_SECRET_BYTES,
            "Ignoring an out-of-range auto_generate length"
        );
        return None;
    }
    let field = CredentialName::parse(secret_def.name.clone()).ok()?;
    if snapshot.secret_provided(&field) != Some(false) {
        return None;
    }
    Some((field, auto.length))
}

/// Whether a manifest-declared generated-secret length is usable.
fn valid_generated_length(length: usize) -> bool {
    (1..=MAX_GENERATED_SECRET_BYTES).contains(&length)
}

/// Generate `length` random bytes, hex-encoded.
///
/// `OsRng` is deliberately the setup path's only entropy call: the value is
/// opaque to callers and never compared in tests, so an injected source would
/// add a port without buying determinism.
fn random_hex(length: usize) -> String {
    let mut bytes = vec![0u8; length];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
