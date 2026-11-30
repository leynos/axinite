//! The `AppBuilder` type, its construction, and top-level assembly flow.

use std::sync::Arc;

use crate::channels::web::log_layer::LogBroadcaster;
use crate::config::{Config, EnvContext};
use crate::db::Database;
use crate::hooks::HookRegistry;
use crate::llm::{LlmProvider, RecordingLlm, SessionManager};
use crate::secrets::SecretsStore;

use super::components::AppComponents;
use super::side_effects::RuntimeSideEffects;

/// Options that control optional init phases.
#[derive(Default)]
pub struct AppBuilderFlags {
    /// Skip the database connection (set by the `--no-db` CLI flag). When true,
    /// `init_database()` logs a warning and continues without a database.
    pub no_db: bool,
    /// Workspace import directory (overrides WORKSPACE_IMPORT_DIR env var if set).
    pub workspace_import_dir: Option<std::path::PathBuf>,
}

/// Construction inputs for [`AppBuilder::new`].
///
/// The `session` and `log_broadcaster` are created before the builder
/// because tracing must be initialized before any init phase runs, and the
/// log broadcaster is part of the tracing layer.
pub struct AppBuilderParams {
    /// Configuration loaded before the builder runs. `init_database()` replaces it
    /// with settings reloaded from the database, if that succeeds.
    pub config: Config,
    /// Flags that decide which optional init phases run.
    pub flags: AppBuilderFlags,
    /// Optional TOML config file. It is overlaid on database settings when
    /// configuration is reloaded and when the LLM settings are re-resolved.
    pub toml_path: Option<std::path::PathBuf>,
    /// Session manager, created ahead of the builder with the tracing setup.
    /// `init_database()` attaches the database to it.
    pub session: Arc<SessionManager>,
    /// Log broadcaster shared with the tracing layer, which feeds log lines to
    /// the web gateway.
    pub log_broadcaster: Arc<LogBroadcaster>,
}

/// Builder that orchestrates the 5 mechanical init phases.
pub struct AppBuilder {
    pub(super) config: Config,
    pub(super) env_context: EnvContext,
    pub(super) flags: AppBuilderFlags,
    pub(super) toml_path: Option<std::path::PathBuf>,
    pub(super) session: Arc<SessionManager>,
    pub(super) log_broadcaster: Arc<LogBroadcaster>,

    // Accumulated state
    pub(super) db: Option<Arc<dyn Database>>,
    pub(super) secrets_store: Option<Arc<dyn SecretsStore + Send + Sync>>,
    /// Confidential endpoint bindings, created with the secrets store.
    pub(super) endpoint_bindings: Option<Arc<crate::extensions::setup::EndpointBindingService>>,

    // Test overrides
    pub(super) llm_override: Option<Arc<dyn LlmProvider>>,

    // Backend-specific handles needed by secrets store
    pub(super) handles: Option<crate::db::DatabaseHandles>,
    pub(super) relay_config: Option<crate::config::RelayConfig>,
    pub(super) gateway_token: Option<String>,
}

impl AppBuilder {
    /// Create a new builder.
    pub fn new(params: AppBuilderParams) -> Self {
        Self::new_with_context(params, crate::bootstrap::capture_config_env_context())
    }

    /// Create a builder using the environment snapshot resolved by its owner.
    ///
    /// Startup uses this constructor to keep configuration, secret injection,
    /// and downstream setup on one explicit environment boundary.
    pub fn new_with_context(params: AppBuilderParams, env_context: EnvContext) -> Self {
        Self {
            config: params.config,
            env_context: env_context.clone(),
            flags: params.flags,
            toml_path: params.toml_path,
            session: params.session,
            log_broadcaster: params.log_broadcaster,
            db: None,
            secrets_store: None,
            endpoint_bindings: None,
            llm_override: None,
            handles: None,
            relay_config: crate::config::RelayConfig::from_context(&env_context),
            gateway_token: env_context.get_owned("GATEWAY_AUTH_TOKEN"),
        }
    }

    /// Inject a pre-created database, skipping `init_database()`.
    pub fn with_database(&mut self, db: Arc<dyn Database>) {
        // Capture the backend handles so satellite stores such as endpoint
        // bindings work on the injected-database path too. `init_database`
        // returns early in this case.
        self.handles = Some(db.backend_handles());
        self.db = Some(db);
    }

    /// Inject a pre-created LLM provider, skipping `init_llm()`.
    pub fn with_llm(&mut self, llm: Arc<dyn LlmProvider>) {
        self.llm_override = Some(llm);
    }

    /// Resolves the LLM provider: returns the injected override if present,
    /// otherwise validates credentials and delegates to `init_llm()`.
    async fn resolve_llm(
        &mut self,
    ) -> Result<
        (
            Arc<dyn LlmProvider>,
            Option<Arc<dyn LlmProvider>>,
            Option<Arc<RecordingLlm>>,
        ),
        anyhow::Error,
    > {
        if let Some(llm) = self.llm_override.take() {
            return Ok((llm, None, None));
        }
        // Validate credentials only when not using an override.
        self.validate_llm_config()?;
        self.init_llm().await
    }

    /// Validates that LLM credentials are configured for non-nearai backends.
    pub(super) fn validate_llm_config(&self) -> Result<(), anyhow::Error> {
        if self.config.llm.backend != "nearai" && self.config.llm.provider.is_none() {
            let backend = &self.config.llm.backend;
            anyhow::bail!(
                "LLM_BACKEND={backend} is configured but no credentials were found. \
                 Set the appropriate API key environment variable or run the setup wizard."
            );
        }
        Ok(())
    }

    /// Run all init phases in order and return the assembled components
    /// along with deferred runtime side effects.
    ///
    /// This method performs pure construction without activating background
    /// tasks or I/O-heavy operations. Call `side_effects.start()` to
    /// activate deferred work (workspace import, seeding, embedding backfill,
    /// stale job cleanup).
    pub async fn build_components(
        self,
    ) -> Result<(AppComponents, RuntimeSideEffects), anyhow::Error> {
        let (components, side_effects, _) = self.build_components_with_context().await?;
        Ok((components, side_effects))
    }

    /// Build components and return the environment snapshot after credential
    /// overlays have been applied.
    pub async fn build_components_with_context(
        mut self,
    ) -> Result<(AppComponents, RuntimeSideEffects, EnvContext), anyhow::Error> {
        self.init_database().await?;
        self.init_secrets().await?;

        let (llm, cheap_llm, recording_handle) = self.resolve_llm().await?;
        let (safety, tools, embeddings, workspace) = self.init_tools(&llm).await?;

        // Create hook registry early so runtime extension activation can register hooks.
        let hooks = Arc::new(HookRegistry::new());

        let (
            mcp_session_manager,
            mcp_process_manager,
            wasm_tool_runtime,
            extension_manager,
            catalog_entries,
            dev_loaded_tool_names,
        ) = self.init_extensions(&tools, &hooks).await?;

        // Capture workspace import directory for deferred side effects.
        let workspace_import_dir = self.flags.workspace_import_dir.clone();

        // Skills system
        let (skill_registry, skill_catalog) = self.init_skills(&tools).await?;

        let (context_manager, cost_guard) = self.init_metering();

        tracing::debug!(
            "Tool registry initialized with {} total tools",
            tools.count()
        );

        let embeddings_available = embeddings.is_some();
        let components = AppComponents {
            config: self.config,
            db: self.db.clone(),
            secrets_store: self.secrets_store,
            llm,
            cheap_llm,
            safety,
            tools,
            embeddings,
            workspace: workspace.clone(),
            extension_manager,
            mcp_session_manager,
            mcp_process_manager,
            wasm_tool_runtime,
            log_broadcaster: self.log_broadcaster,
            context_manager,
            hooks,
            skill_registry,
            skill_catalog,
            cost_guard,
            recording_handle,
            session: self.session,
            catalog_entries,
            dev_loaded_tool_names,
        };

        let side_effects = RuntimeSideEffects::new(
            self.db,
            workspace,
            workspace_import_dir,
            embeddings_available,
        );

        Ok((components, side_effects, self.env_context))
    }

    /// Convenience wrapper that builds components and immediately starts
    /// runtime side effects.
    ///
    /// This is equivalent to calling `build_components()`, then
    /// `side_effects.start()`, then awaiting workspace bootstrap completion.
    /// Use `build_components()` directly when you need control over
    /// side-effect timing (e.g., in tests).
    pub async fn build_all(self) -> Result<AppComponents, anyhow::Error> {
        let (components, side_effects) = self.build_components().await?;
        side_effects.start()?.wait_until_bootstrapped().await?;
        Ok(components)
    }
}

/// Build the endpoint-binding service when a database backend is available.
pub(super) fn build_endpoint_bindings(
    crypto: &Arc<crate::secrets::SecretsCrypto>,
    handles: &crate::db::DatabaseHandles,
) -> Option<Arc<crate::extensions::setup::EndpointBindingService>> {
    crate::db::create_endpoint_binding_repository(handles).map(|repository| {
        Arc::new(crate::extensions::setup::EndpointBindingService::new(
            repository,
            Arc::clone(crypto),
        ))
    })
}
