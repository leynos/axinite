//! The public `exec_code` tool.
//!
//! The tool validates the caller's request, requires a caller-issued
//! [`BrokerContext`], and hands the run to one supervised helper process. It
//! never links the interpreter and never invokes a tool directly: nested
//! effects go through [`BrokerContext::mediate`].

use std::time::Duration;

use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::context::JobContext;
use crate::tools::monty::broker::{BrokerContext, BrokerDenial};
use crate::tools::monty::is_python_identifier;
use crate::tools::monty::runner::{HelperProgram, RunError, RunLimits, RunRequest, Supervisor};
use crate::tools::{ApprovalRequirement, HostedToolEligibility, NativeTool, ToolError, ToolOutput};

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
pub struct ExecCodeTool {
    program: Option<HelperProgram>,
}

impl ExecCodeTool {
    /// Creates the tool using the helper resolution rules.
    pub fn new() -> Self {
        Self {
            program: HelperProgram::resolve().ok(),
        }
    }

    /// Creates the tool with an explicit helper executable.
    pub fn with_helper(path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            program: Some(HelperProgram::at(path)),
        }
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
            .broker
            .as_ref()
            .ok_or_else(|| ToolError::NotAuthorized(BrokerDenial::unavailable().message))?;
        verify_attenuation(broker, &request.allowed)?;
        let program = self.program.clone().ok_or_else(|| {
            ToolError::ExecutionFailed("the Monty helper is not available".into())
        })?;
        let supervisor = Supervisor::with_program(program);
        let outcome = supervisor
            .run(
                RunRequest {
                    run_id: Uuid::new_v4().to_string(),
                    code: request.code,
                    entrypoint: request.entrypoint,
                    params: request.inputs,
                    state: request.state,
                    limits: request.limits,
                },
                broker,
                ctx,
            )
            .await
            .map_err(|error| scrub_error(run_error(error), &sensitive))?;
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
    let array = value
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("allowed_tools must be an array of tool names"))?;
    let mut names = Vec::with_capacity(array.len());
    for entry in array {
        let name = entry
            .as_str()
            .ok_or_else(|| invalid("allowed_tools must contain only strings"))?;
        if names.iter().any(|existing| existing == name) {
            return Err(invalid("allowed_tools contains a duplicate name"));
        }
        names.push(name.to_string());
    }
    Ok(names)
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

/// Replace every textual occurrence of a sensitive input value in `message`.
///
/// Values shorter than four characters are left alone: removing them would
/// mangle ordinary prose without protecting a meaningful secret.
fn scrub(message: &str, sensitive: &[String]) -> String {
    let mut text = message.to_string();
    for fragment in sensitive {
        if fragment.len() >= 4 {
            text = text.replace(fragment, "[REDACTED]");
        }
    }
    text
}

/// The string form of every leaf value in the call's sensitive inputs.
fn sensitive_fragments(params: &Value) -> Vec<String> {
    fn collect(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => out.push(text.clone()),
            Value::Array(items) => items.iter().for_each(|item| collect(item, out)),
            Value::Object(map) => map.values().for_each(|item| collect(item, out)),
            Value::Number(number) => out.push(number.to_string()),
            Value::Bool(flag) => out.push(flag.to_string()),
            Value::Null => {}
        }
    }
    let mut out = Vec::new();
    for key in ["params", "state"] {
        if let Some(value) = params.get(key) {
            collect(value, &mut out);
        }
    }
    // Longest first, so a value that contains another is removed whole.
    out.sort_by_key(|fragment| std::cmp::Reverse(fragment.len()));
    out.dedup();
    out
}

/// Scrub a tool error's message without changing its class.
fn scrub_error(error: ToolError, sensitive: &[String]) -> ToolError {
    match error {
        ToolError::ExecutionFailed(message) => {
            ToolError::ExecutionFailed(scrub(&message, sensitive))
        }
        ToolError::NotAuthorized(message) => ToolError::NotAuthorized(scrub(&message, sensitive)),
        ToolError::InvalidParameters(message) => {
            ToolError::InvalidParameters(scrub(&message, sensitive))
        }
        other => other,
    }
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
