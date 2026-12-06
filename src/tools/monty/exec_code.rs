//! The public `exec_code` tool.
//!
//! The tool validates the caller's request, requires a caller-issued
//! [`BrokerContext`], and hands the run to one supervised helper process. It
//! never links the interpreter and never invokes a tool directly: nested
//! effects go through [`BrokerContext::mediate`].

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::context::JobContext;
use crate::tools::monty::broker::{BrokerContext, BrokerDenial};
use crate::tools::monty::is_python_identifier;
mod scrub;

use scrub::{scrub_run_error, sensitive_fragments};

use crate::tools::monty::runner::{
    HelperProgram, HelperUnavailable, MAX_CONCURRENT_RUNS, RunError, RunLimits, RunObserver,
    RunRequest, Supervisor,
};
use crate::tools::{ApprovalRequirement, HostedToolEligibility, NativeTool, ToolError, ToolOutput};
use tokio::sync::Semaphore;

/// Default wall-clock budget for one run.
pub const DEFAULT_DEADLINE: Duration = Duration::from_secs(120);

/// Hard ceiling on the wall-clock budget a caller may request.
pub const MAX_DEADLINE: Duration = Duration::from_secs(300);

/// The largest guest source the tool accepts.
///
/// The frame ceiling bounds the request too, but checking here refuses an
/// oversized program before it is copied into a request structure.
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;

/// The guest heap ceiling the helper enforces.
pub const MAX_GUEST_MEMORY_BYTES: u64 = 64 * 1024 * 1024;

/// The recursion ceiling the helper enforces.
pub const MAX_RECURSION_DEPTH: u64 = 256;

/// Executes bounded Python through the isolated Monty helper.
///
/// Every dependency — the resolved helper, the admission pool and the run
/// observer — is supplied at construction. The composition root resolves the
/// ambient environment once; the execute path only uses these values.
pub struct ExecCodeTool {
    program: Result<HelperProgram, HelperUnavailable>,
    pool: Arc<Semaphore>,
    observer: Option<Arc<dyn RunObserver>>,
}

impl ExecCodeTool {
    /// Creates the tool with explicit dependencies.
    pub fn with_dependencies(
        program: Result<HelperProgram, HelperUnavailable>,
        pool: Arc<Semaphore>,
        observer: Option<Arc<dyn RunObserver>>,
    ) -> Self {
        Self {
            program,
            pool,
            observer,
        }
    }

    /// Creates a parse/schema instance without resolving a helper.
    ///
    /// `execute` fails with the typed reason until the composition root
    /// supplies a resolved helper through [`ExecCodeTool::with_dependencies`].
    pub fn new() -> Self {
        Self::with_dependencies(
            Err(HelperUnavailable::MissingSibling),
            Arc::new(Semaphore::new(MAX_CONCURRENT_RUNS)),
            None,
        )
    }

    /// Creates the tool with an explicit helper and a private admission pool.
    pub fn with_helper(path: impl Into<std::path::PathBuf>) -> Self {
        Self::with_dependencies(
            Ok(HelperProgram::at(path)),
            Arc::new(Semaphore::new(MAX_CONCURRENT_RUNS)),
            None,
        )
    }

    fn parse(&self, params: &Value) -> Result<ParsedRequest, ToolError> {
        let object = params
            .as_object()
            .ok_or_else(|| invalid("arguments must be a JSON object"))?;
        let code = object
            .get("code")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("code must be a string"))?;
        if code.trim().is_empty() {
            return Err(invalid("code must not be empty"));
        }
        if code.len() > MAX_SOURCE_BYTES {
            return Err(invalid(format!("code exceeds {MAX_SOURCE_BYTES} bytes")));
        }
        let allowed = parse_allowed(object.get("allowed_tools"))?;
        let entrypoint = match object.get("entrypoint") {
            None => "main".to_string(),
            Some(Value::String(value)) => value.clone(),
            Some(_) => return Err(invalid("entrypoint must be a string")),
        };
        if !is_python_identifier(&entrypoint) || monty_protocol::is_reserved_entrypoint(&entrypoint)
        {
            return Err(invalid(
                "entrypoint must be a non-reserved Python identifier",
            ));
        }
        let inputs = parse_object(object.get("params"), "params")?;
        let state = parse_object(object.get("state"), "state")?;
        let limits = parse_limits(object.get("limits"))?;
        Ok(ParsedRequest {
            code: code.to_string(),
            allowed,
            entrypoint,
            inputs,
            state,
            limits,
        })
    }
}

impl Default for ExecCodeTool {
    fn default() -> Self {
        Self::new()
    }
}

struct ParsedRequest {
    code: String,
    allowed: Vec<String>,
    entrypoint: String,
    inputs: Value,
    state: Value,
    limits: RunLimits,
}

impl NativeTool for ExecCodeTool {
    fn name(&self) -> &str {
        "exec_code"
    }

    fn description(&self) -> &str {
        "Execute bounded Python in an isolated helper. The program receives \
         params and state, may call only the explicitly allowed tools, and \
         must return an object containing an object `state`."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "code": {
                    "type": "string",
                    "description": "The body of the async entrypoint function."
                },
                "allowed_tools": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Tool names the program may call. Empty means none."
                },
                // Free-form objects: any members are accepted, but the value
                // must be an object because the helper parses it as one.
                "params": {
                    "type": ["object", "null"],
                    "properties": {},
                    "description": "Inputs passed as `params`; null means none."
                },
                "state": {
                    "type": ["object", "null"],
                    "properties": {},
                    "description": "Initial state passed as `state`."
                },
                "entrypoint": {
                    "type": "string",
                    "description": "Entrypoint name. Defaults to main."
                },
                "limits": {
                    "type": "object",
                    "properties": {
                        "deadline_ms": {"type": "integer"},
                        "max_memory_bytes": {"type": "integer"},
                        "max_recursion_depth": {"type": "integer"}
                    },
                    "additionalProperties": false
                }
            },
            "required": ["code", "allowed_tools"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, params: Value, ctx: &JobContext) -> Result<ToolOutput, ToolError> {
        let start = std::time::Instant::now();
        let request = self.parse(&params)?;
        // The values this call marks sensitive are known here; the leak
        // detector only knows credential shapes, so an opaque value echoed by
        // a guest exception would otherwise survive.
        let sensitive = sensitive_fragments(&params);
        let broker = ctx
            .monty_broker()
            .ok_or_else(|| ToolError::NotAuthorized(BrokerDenial::unavailable().message))?;
        verify_attenuation(&broker, &request.allowed)?;
        let program = self.program.clone().map_err(|reason| {
            ToolError::ExecutionFailed(format!("the Monty helper is unavailable: {reason}"))
        })?;
        let mut supervisor = Supervisor::with_pool(program, Arc::clone(&self.pool));
        if let Some(observer) = &self.observer {
            supervisor = supervisor.with_observer(Arc::clone(observer));
        }
        let outcome = supervisor
            .run(
                RunRequest {
                    // Opaque to the guest and generated per call. The deadline
                    // is measured on the tokio clock, so a paused-time test
                    // needs no second clock source.
                    run_id: Uuid::new_v4().to_string(),
                    code: request.code,
                    entrypoint: request.entrypoint,
                    params: request.inputs,
                    state: request.state,
                    limits: request.limits,
                },
                &broker,
                ctx,
            )
            .await
            .map_err(|error| scrub_run_error(error, &sensitive))?;
        Ok(ToolOutput::success(
            json!({"result": outcome.result, "state": outcome.state}),
            start.elapsed(),
        ))
    }

    fn requires_approval(&self, _params: &Value) -> ApprovalRequirement {
        ApprovalRequirement::UnlessAutoApproved
    }

    fn execution_timeout(&self) -> Duration {
        MAX_DEADLINE + Duration::from_secs(30)
    }

    fn sensitive_params(&self) -> &[&str] {
        &["code", "params", "state"]
    }

    fn hosted_tool_eligibility(&self) -> HostedToolEligibility {
        HostedToolEligibility::ApprovalGated
    }
}

fn verify_attenuation(broker: &BrokerContext, requested: &[String]) -> Result<(), ToolError> {
    let table = broker.table();
    if table.len() != requested.len() {
        return Err(ToolError::NotAuthorized(
            "the caller's broker does not match the requested tools".into(),
        ));
    }
    for name in requested {
        if table.index_of(name).is_none() {
            return Err(ToolError::NotAuthorized(format!(
                "tool {name:?} is not in the caller's broker"
            )));
        }
    }
    Ok(())
}

fn parse_allowed(value: Option<&Value>) -> Result<Vec<String>, ToolError> {
    crate::tools::monty::allowed_tools(value).map_err(invalid)
}

/// Parse an optional object field, treating absent and explicit `null` alike.
///
/// The plan specifies that `null` normalizes to the empty object: a caller
/// that serializes an absent optional as `null` should not be refused.
fn parse_object(value: Option<&Value>, field: &str) -> Result<Value, ToolError> {
    match value {
        None | Some(Value::Null) => Ok(json!({})),
        Some(Value::Object(_)) => Ok(value.cloned().unwrap_or_else(|| json!({}))),
        Some(_) => Err(invalid(format!("{field} must be a JSON object"))),
    }
}

fn parse_limits(value: Option<&Value>) -> Result<RunLimits, ToolError> {
    let mut limits = RunLimits::default();
    let Some(object) = value else {
        return Ok(limits);
    };
    let object = object
        .as_object()
        .ok_or_else(|| invalid("limits must be a JSON object"))?;
    // The advertised schema sets `additionalProperties: false`; the parser
    // must not silently ignore a misspelled key that the schema would reject.
    if let Some(key) = object.keys().find(|key| {
        !matches!(
            key.as_str(),
            "deadline_ms" | "max_memory_bytes" | "max_recursion_depth"
        )
    }) {
        return Err(invalid(format!("limits.{key} is not a known limit")));
    }
    if let Some(deadline) = bounded(object, "deadline_ms", 1, MAX_DEADLINE.as_millis() as u64)? {
        limits.deadline = Duration::from_millis(deadline);
    }
    if let Some(memory) = bounded(object, "max_memory_bytes", 1, MAX_GUEST_MEMORY_BYTES)? {
        limits.max_memory_bytes = memory;
    }
    if let Some(depth) = bounded(object, "max_recursion_depth", 1, MAX_RECURSION_DEPTH)? {
        limits.max_recursion_depth = depth;
    }
    Ok(limits)
}

fn bounded(
    object: &Map<String, Value>,
    field: &str,
    minimum: u64,
    maximum: u64,
) -> Result<Option<u64>, ToolError> {
    let Some(value) = object.get(field) else {
        return Ok(None);
    };
    let number = value
        .as_u64()
        .ok_or_else(|| invalid(format!("limits.{field} must be a positive integer")))?;
    if number < minimum || number > maximum {
        return Err(invalid(format!(
            "limits.{field} must be between {minimum} and {maximum}"
        )));
    }
    Ok(Some(number))
}

fn run_error(error: RunError) -> ToolError {
    match error {
        // A refused callback is an authorization outcome; a callback whose
        // tool was allowed and then failed is an execution outcome.
        RunError::ToolDenied(denial)
            if matches!(denial.code, monty_protocol::DenialCode::ToolFailed) =>
        {
            ToolError::ExecutionFailed(format!("{}: {}", denial_name(denial.code), denial.message))
        }
        // The callback's arguments violated the tool's contract: a
        // caller-side error, not a policy refusal.
        RunError::ToolDenied(denial)
            if matches!(denial.code, monty_protocol::DenialCode::ContractError) =>
        {
            ToolError::InvalidParameters(format!(
                "{}: {}",
                denial_name(denial.code),
                denial.message
            ))
        }
        RunError::ToolDenied(denial) => {
            ToolError::NotAuthorized(format!("{}: {}", denial_name(denial.code), denial.message))
        }
        RunError::RequestTooLarge => {
            ToolError::InvalidParameters("the code run request exceeds the frame limit".to_string())
        }
        RunError::InvalidLimit => {
            ToolError::InvalidParameters("the code run deadline is not representable".to_string())
        }
        other => ToolError::ExecutionFailed(other.to_string()),
    }
}

fn denial_name(code: monty_protocol::DenialCode) -> &'static str {
    match code {
        monty_protocol::DenialCode::NotAllowed => "not_allowed",
        monty_protocol::DenialCode::ApprovalRequired => "approval_required",
        monty_protocol::DenialCode::PolicyDenied => "policy_denied",
        monty_protocol::DenialCode::ToolFailed => "tool_failed",
        monty_protocol::DenialCode::ContractError => "contract_error",
        monty_protocol::DenialCode::RecursionDenied => "recursion_denied",
        monty_protocol::DenialCode::BrokerUnavailable => "broker_unavailable",
    }
}

fn invalid(message: impl Into<String>) -> ToolError {
    ToolError::InvalidParameters(message.into())
}

#[cfg(test)]
mod tests;
