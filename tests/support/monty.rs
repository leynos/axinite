//! Shared scaffolding for the `exec_code` end-to-end and supervisor tests.
//!
//! The helper executable is discovered from `AXINITE_MONTY_HELPER`, which
//! `make test-monty-e2e` sets after building the out-of-workspace package.
//! Without an override the same sibling search the parent performs is used,
//! so `make test-monty-release` can exercise the staged pair from its own
//! directory. When neither finds a file, a test reports itself as skipped so
//! the ordinary suite does not fail on a host that never built the helper.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axinite::config::{EnvContext, SafetyConfig};
use axinite::context::JobContext;
use axinite::safety::SafetyLayer;
use axinite::tools::monty::broker::{BrokerContext, BrokerServices, CallerPolicy};
use axinite::tools::monty::exec_code::ExecCodeTool;
use axinite::tools::monty::runner::HelperProgram;
use axinite::tools::{ApprovalRequirement, NativeTool, Tool, ToolError, ToolOutput, ToolRegistry};
use serde_json::{Value, json};

/// The environment variable naming the built helper.
pub const HELPER_ENV: &str = "AXINITE_MONTY_HELPER";

/// The helper path, from `AXINITE_MONTY_HELPER` or beside the test binary.
///
/// The fallback is the parent's own resolution rule: a staged or installed
/// pair carries the helper in the same directory. Running the suite from that
/// directory therefore tests the deployment contract rather than an injected
/// override.
pub fn helper_path() -> Option<PathBuf> {
    if let Some(path) = EnvContext::capture_ambient().get(HELPER_ENV) {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    HelperProgram::resolve()
        .ok()
        .map(|program| program.path().to_path_buf())
        .filter(|path| path.is_file())
}

/// The helper path, or `None` after reporting that the test is skipped.
pub fn skip_without_helper() -> Option<PathBuf> {
    let helper = helper_path();
    if helper.is_none() {
        eprintln!("skipping: {HELPER_ENV} does not name a helper executable");
    }
    helper
}

/// The helper path, requiring a present path when the gate exports one.
///
/// `make test-monty-e2e` exports `AXINITE_MONTY_HELPER` after building the
/// helper, so a set-but-missing path must fail the gate rather than silently
/// skip the test. Without the variable the ordinary suite still skips.
pub fn require_helper() -> Option<PathBuf> {
    let helper = helper_path();
    if helper.is_none() && EnvContext::capture_ambient().get(HELPER_ENV).is_some() {
        panic!("{HELPER_ENV} was set but does not name a helper executable");
    }
    helper
}

/// A tool stub whose observable contract is a call counter and a fixed result.
pub struct Stub {
    name: &'static str,
    calls: Arc<AtomicUsize>,
    approval: ApprovalRequirement,
    result: Value,
    failure: Option<ToolError>,
}

impl NativeTool for Stub {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        "end-to-end stub"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {"message": {"type": "string"}},
            "additionalProperties": false
        })
    }

    async fn execute(&self, params: Value, _ctx: &JobContext) -> Result<ToolOutput, ToolError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(error) = &self.failure {
            return Err(match error {
                ToolError::NotAuthorized(message) => ToolError::NotAuthorized(message.clone()),
                other => ToolError::ExecutionFailed(other.to_string()),
            });
        }
        let result = if self.result.is_null() {
            json!({"echoed": params.get("message").cloned().unwrap_or(Value::Null)})
        } else {
            self.result.clone()
        };
        Ok(ToolOutput::success(result, Duration::from_millis(1)))
    }

    fn requires_approval(&self, _params: &Value) -> ApprovalRequirement {
        self.approval
    }
}

/// Builds a stub that echoes `message` unless a fixed result is supplied.
pub fn stub(
    name: &'static str,
    calls: &Arc<AtomicUsize>,
    approval: ApprovalRequirement,
    result: Value,
) -> Arc<dyn Tool> {
    Arc::new(Stub {
        name,
        calls: Arc::clone(calls),
        approval,
        result,
        failure: None,
    })
}

/// Builds a stub that fails with the caller-facing remote rejection.
pub fn failing_stub(
    name: &'static str,
    calls: &Arc<AtomicUsize>,
    failure: ToolError,
) -> Arc<dyn Tool> {
    Arc::new(Stub {
        name,
        calls: Arc::clone(calls),
        approval: ApprovalRequirement::Never,
        result: Value::Null,
        failure: Some(failure),
    })
}

/// The caller policy used by these tests.
pub fn policy() -> CallerPolicy {
    CallerPolicy {
        user_id: "e2e".to_string(),
        hook_context: "chat".to_string(),
        auto_approved: Default::default(),
        permitted: Default::default(),
    }
}

/// Builds a job context carrying a broker for the requested tools.
pub async fn context_with(tools: Vec<Arc<dyn Tool>>, requested: &[&str]) -> JobContext {
    context_with_policy(tools, requested, policy()).await
}

/// Builds a job context with an explicit caller policy.
pub async fn context_with_policy(
    tools: Vec<Arc<dyn Tool>>,
    requested: &[&str],
    policy: CallerPolicy,
) -> JobContext {
    let registry = ToolRegistry::new();
    for tool in tools {
        registry.register_sync(tool);
    }
    let names: Vec<String> = requested.iter().map(|name| (*name).to_string()).collect();
    let services = BrokerServices {
        tools: Arc::new(registry),
        safety: Arc::new(SafetyLayer::new(&SafetyConfig {
            max_output_length: 100_000,
            injection_check_enabled: false,
        })),
        hooks: None,
        policy,
    };
    let broker = BrokerContext::new(services, &names).await.expect("broker");
    let mut ctx = JobContext::default();
    ctx.set_monty_broker(Arc::new(broker));
    ctx
}

/// Runs one guest program against `helper`.
pub async fn run(
    helper: &Path,
    ctx: &JobContext,
    code: &str,
    allowed: &[&str],
) -> Result<ToolOutput, ToolError> {
    let params = json!({"code": code, "allowed_tools": allowed});
    NativeTool::execute(&ExecCodeTool::with_helper(helper), params, ctx).await
}

/// The guest inputs one run may supply besides its source.
pub struct RunInputs<'a> {
    /// Tool names the guest may call.
    pub allowed: &'a [&'a str],
    /// The `params` object the guest receives.
    pub params: Value,
}

/// Runs one guest program with explicit inputs.
pub async fn run_with_inputs(
    helper: &Path,
    ctx: &JobContext,
    code: &str,
    inputs: RunInputs<'_>,
) -> Result<ToolOutput, ToolError> {
    let arguments = json!({
        "code": code,
        "allowed_tools": inputs.allowed,
        "params": inputs.params,
    });
    NativeTool::execute(&ExecCodeTool::with_helper(helper), arguments, ctx).await
}

/// Writes an executable shell script into `directory`.
pub fn write_script(directory: &Path, name: &str, body: &str) -> PathBuf {
    let path = directory.join(name);
    std::fs::write(&path, body).expect("write script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod script");
    }
    path
}

/// Encodes one length-framed protocol frame.
pub fn frame(payload: &str) -> Vec<u8> {
    let length = u32::try_from(payload.len()).expect("frame length fits");
    let mut bytes = length.to_be_bytes().to_vec();
    bytes.extend_from_slice(payload.as_bytes());
    bytes
}

/// Writes a binary frame file a fake helper can replay with `cat`.
pub fn write_frames(path: &Path, payloads: &[&str]) {
    let mut bytes = Vec::new();
    for payload in payloads {
        bytes.extend_from_slice(&frame(payload));
    }
    std::fs::write(path, bytes).expect("write frames");
}

/// The `hello` frame every helper sends first.
pub fn hello_frame() -> Vec<u8> {
    frame(r#"{"kind":"hello","protocol_version":1}"#)
}
