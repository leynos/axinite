//! Warms wasmtime's on-disk compilation cache for the dev WASM tools.
//!
//! Every end-to-end trace rig loads the tools built under `tools-src/`. This
//! module holds one preparation test, which `make prepare-wasm-cache` runs
//! alone before the timed suite so that no test pays for a cold compile. It
//! fails if any discovered tool does not load, since the cache would then be
//! left cold for that tool.
//!
//! `make test-workspace` and `make test-matrix` both run it. It loads with
//! `load_dev_tools` and with `github_wasm_wrapper`, whose schema fixture uses
//! other engine settings and so has its own cache key.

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
    // The schema-exposure tests use other engine settings, so wasmtime keys
    // their compiled module separately. This also builds the GitHub tool if no
    // one has, so run it before looking for build artefacts.
    github_wasm_wrapper().await?;
    // An empty install directory, so that every built artefact is loaded.
    let install_dir = tempfile::tempdir()?;
    let results = load_dev_tools(&loader, install_dir.path()).await?;
    // Individual load failures do not fail the call itself.
    anyhow::ensure!(
        results.errors.is_empty(),
        "dev WASM tools failed to load: {:?}",
        results.errors
    );
    anyhow::ensure!(
        !results.loaded.is_empty(),
        "no dev WASM tool was loaded; run `make build-github-tool-wasm` first"
    );
    Ok(())
}
