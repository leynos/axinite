//! Warms wasmtime's on-disk compilation cache for the dev WASM tools.

use std::sync::Arc;

use axinite::config::WasmConfig;
use axinite::testing::github_wasm_wrapper;
use axinite::tools::ToolRegistry;
use axinite::tools::wasm::{WasmToolLoader, WasmToolRuntime, load_dev_tools};

/// Every test rig loads the dev tools built under `tools-src/`, so with an
/// empty cache each one pays for compiling them inside its own response waits.
/// `make prepare-wasm-cache` runs this test alone before nextest, with the
/// engine settings the tests resolve to.
#[tokio::test]
async fn a_dev_wasm_cache_preparation() -> anyhow::Result<()> {
    let runtime = WasmToolRuntime::new(WasmConfig::default().to_runtime_config())?;
    let loader = WasmToolLoader::new(Arc::new(runtime), Arc::new(ToolRegistry::new()));
    // An empty install directory, so that every built artefact is loaded.
    let install_dir = tempfile::tempdir()?;
    load_dev_tools(&loader, install_dir.path()).await?;
    // The schema-exposure tests use other engine settings, so wasmtime keys
    // their compiled module separately.
    github_wasm_wrapper().await?;
    Ok(())
}
