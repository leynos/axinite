//! Shared fixture for manager-level setup tests.
//!
//! Installs a synthetic tool or channel manifest with one credential and two
//! endpoints. Nothing contacts the endpoint's host; the planner is offline.

use std::sync::Arc;

use crate::extensions::activation::{WasmChannelActivationPort, WasmToolActivationPort};
use crate::extensions::setup::binding_test_support::{MemoryRepository, crypto};
use crate::extensions::setup::{
    CredentialName, EndpointBindingRepository, EndpointName, FieldKey, SetupOperation,
};
use crate::extensions::{
    ExtensionManager, ExtensionManagerConfig, FieldOutcome, NoOpDiscovery, NoOpMcpActivation,
    NoOpWasmChannelActivation, NoOpWasmToolActivation,
};
use crate::secrets::{InMemorySecretsStore, SecretsStore};
use crate::testing::credentials::TEST_CRYPTO_KEY;
use crate::tools::ToolRegistry;

/// Synthetic tool manifest: one secret and two endpoints, one optional.
pub(super) const TOOL_MANIFEST: &str = r#"{
  "setup": {
    "fields": [
      {"type": "secret", "name": "token", "prompt": "API token"},
      {"type": "endpoint", "name": "calendar", "kind": "caldav", "prompt": "Calendar URL"},
      {"type": "endpoint", "name": "contacts", "kind": "carddav", "prompt": "Contacts URL", "optional": true}
    ]
  }
}"#;

/// Synthetic channel manifest with one auto-generated secret.
pub(super) const CHANNEL_MANIFEST: &str = r#"{
  "name": "demo-channel",
  "setup": {
    "required_secrets": [
      {"name": "webhook_secret", "prompt": "Webhook signing secret for the demo channel integration", "auto_generate": {"length": 16}},
      {"name": "api_key", "prompt": "API key for the demo channel integration provider"}
    ]
  }
}"#;

pub(super) struct Fixture {
    pub(super) manager: ExtensionManager,
    pub(super) secrets: Arc<dyn SecretsStore + Send + Sync>,
    pub(super) repository: Arc<MemoryRepository>,
    pub(super) _dir: tempfile::TempDir,
}

pub(super) fn fixture() -> Fixture {
    build_fixture("jmap", TOOL_MANIFEST)
}

pub(super) fn channel_fixture() -> Fixture {
    build_channel_fixture("demo-channel", CHANNEL_MANIFEST)
}

/// Build a channel fixture from an explicit manifest.
///
/// The shared fixture writes both installed markers; removing the tool marker
/// makes the extension resolve as a channel.
pub(super) fn build_channel_fixture(name: &str, manifest: &str) -> Fixture {
    let fixture = build_fixture(name, manifest);
    ambient_fs::remove_file(
        fixture
            ._dir
            .path()
            .join("tools")
            .join(format!("{name}.wasm")),
    )
    .expect("remove the tool marker");
    fixture
}

pub(super) fn fixture_with_store(store: Arc<dyn SecretsStore + Send + Sync>) -> Fixture {
    build_fixture_with("jmap", TOOL_MANIFEST, Some(store))
}

/// Build a fixture whose manager has no endpoint-binding service, modelling a
/// deployment that could not initialize endpoint crypto.
pub(super) fn fixture_without_bindings(name: &str, manifest: &str) -> Fixture {
    build_fixture_full(name, manifest, None, false)
}

pub(super) fn build_fixture(name: &str, manifest: &str) -> Fixture {
    build_fixture_with(name, manifest, None)
}

pub(super) fn build_fixture_with(
    name: &str,
    manifest: &str,
    store: Option<Arc<dyn SecretsStore + Send + Sync>>,
) -> Fixture {
    build_fixture_full(name, manifest, store, true)
}

/// Activation ports injected into a fixture.
pub(super) struct ActivationPorts {
    pub(super) tool: Arc<dyn WasmToolActivationPort>,
    pub(super) channel: Arc<dyn WasmChannelActivationPort>,
    pub(super) provider: Arc<dyn crate::extensions::setup::SetupProviderValidator>,
}

impl ActivationPorts {
    /// The no-op ports, which report every activation as failed.
    fn noop() -> Self {
        Self {
            tool: Arc::new(NoOpWasmToolActivation),
            channel: Arc::new(NoOpWasmChannelActivation),
            provider: Arc::new(crate::extensions::setup::NoopProviderValidator),
        }
    }
}

/// Inputs for one fixture build, grouped to keep the builder signature small.
struct FixtureOptions<'a> {
    name: &'a str,
    manifest: &'a str,
    store: Option<Arc<dyn SecretsStore + Send + Sync>>,
    with_bindings: bool,
    ports: ActivationPorts,
}

fn build_fixture_full(
    name: &str,
    manifest: &str,
    store: Option<Arc<dyn SecretsStore + Send + Sync>>,
    with_bindings: bool,
) -> Fixture {
    build_fixture_ports(FixtureOptions {
        name,
        manifest,
        store,
        with_bindings,
        ports: ActivationPorts::noop(),
    })
}

/// Build a fixture with explicit activation ports.
pub(super) fn build_fixture_with_ports(
    name: &str,
    manifest: &str,
    store: Option<Arc<dyn SecretsStore + Send + Sync>>,
    ports: ActivationPorts,
) -> Fixture {
    build_fixture_ports(FixtureOptions {
        name,
        manifest,
        store,
        with_bindings: true,
        ports,
    })
}

fn build_fixture_ports(options: FixtureOptions<'_>) -> Fixture {
    let FixtureOptions {
        name,
        manifest,
        store,
        with_bindings,
        ports,
    } = options;
    let dir = tempfile::tempdir().expect("temp dir");
    let tools_dir = dir.path().join("tools");
    let channels_dir = dir.path().join("channels");
    ambient_fs::create_dir_all(&tools_dir).expect("tools dir");
    ambient_fs::create_dir_all(&channels_dir).expect("channels dir");
    for target in [&tools_dir, &channels_dir] {
        ambient_fs::write(target.join(format!("{name}.wasm")), b"").expect("wasm marker");
        ambient_fs::write(
            target.join(format!("{name}.capabilities.json")),
            manifest.as_bytes(),
        )
        .expect("manifest");
    }

    let crypto = crypto(TEST_CRYPTO_KEY);
    let secrets: Arc<dyn SecretsStore + Send + Sync> =
        store.unwrap_or_else(|| Arc::new(InMemorySecretsStore::new(Arc::clone(&crypto))));
    let repository = Arc::new(MemoryRepository::default());
    let bindings: Arc<dyn EndpointBindingRepository> = repository.clone();
    let manager = ExtensionManager::new(ExtensionManagerConfig {
        shared_state: crate::extensions::LiveWasmChannelSharedState::default(),
        discovery: Arc::new(NoOpDiscovery),
        relay_config: None,
        gateway_token: None,
        mcp_activation: Arc::new(NoOpMcpActivation),
        wasm_tool_activation: ports.tool,
        wasm_channel_activation: ports.channel,
        mcp_clients: crate::extensions::McpClientsMap::default(),
        secrets: Arc::clone(&secrets),
        tool_registry: Arc::new(ToolRegistry::new()),
        hooks: None,
        wasm_tools_dir: tools_dir,
        wasm_channels_dir: channels_dir,
        tunnel_url: None,
        user_id: "test".to_string(),
        store: None,
        catalog_entries: Vec::new(),
        provider_validator: ports.provider,
        env_context: crate::config::EnvContext::default(),
        endpoint_bindings: with_bindings.then(|| {
            Arc::new(crate::extensions::setup::EndpointBindingService::new(
                bindings, crypto,
            ))
        }),
    });
    Fixture {
        manager,
        secrets,
        repository,
        _dir: dir,
    }
}

pub(super) fn credential(name: &str) -> CredentialName {
    CredentialName::parse(name).expect("valid credential name")
}

pub(super) fn endpoint(name: &str) -> EndpointName {
    EndpointName::parse(name).expect("valid endpoint name")
}

pub(super) fn secret_op(name: &str, value: &str) -> SetupOperation {
    SetupOperation::Secret {
        name: credential(name),
        value: value.to_string(),
    }
}

pub(super) fn endpoint_op(name: &str, url: &str) -> SetupOperation {
    SetupOperation::EndpointSet {
        name: endpoint(name),
        url: url.to_string(),
    }
}

pub(super) fn clear_op(name: &str) -> SetupOperation {
    SetupOperation::EndpointClear {
        name: endpoint(name),
    }
}

pub(super) fn assert_secret_is_stored(result: &crate::extensions::SetupApplication, name: &str) {
    let field = FieldKey::Secret(credential(name));
    assert!(
        result
            .outcomes()
            .iter()
            .any(|report| report.field() == &field && report.outcome() == FieldOutcome::Stored),
        "expected a stored outcome for {field}"
    );
}
