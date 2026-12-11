//! Monty `exec_code` diagnostic check.
//!
//! Reports whether the helper resolves beside the running binary and completes
//! one trivial run. The resolution rule and the supervisor path are the ones
//! `exec_code` uses, so a staged release or a worker image can be checked in
//! place without injecting an override.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use serde_json::json;

use crate::config::SafetyConfig;
use crate::context::JobContext;
use crate::safety::SafetyLayer;
use crate::tools::monty::broker::{BrokerContext, BrokerServices, CallerPolicy};
use crate::tools::monty::exec_code::{ExecCodeTool, MAX_DEADLINE};
use crate::tools::monty::runner::{
    HELPER_ENV, HelperProgram, HelperUnavailable, RunError, RunLimits, RunRequest, Supervisor,
};
use crate::tools::{ApprovalRequirement, NativeTool, ToolError, ToolOutput, ToolRegistry};

use super::CheckResult;

/// Probe the installed helper with one minimal run.
pub(super) async fn check_monty_helper() -> CheckResult {
    check_monty_resolved(HelperProgram::resolve_detailed()).await
}

/// The resolution decision, split out so the skip path is testable.
async fn check_monty_resolved(resolved: Result<HelperProgram, HelperUnavailable>) -> CheckResult {
    match resolved {
        Ok(program) => check_monty_with_program(program).await,
        Err(reason) => CheckResult::Skip(skip_message(reason)),
    }
}

/// The operator-facing reason the helper is unavailable.
fn skip_message(reason: HelperUnavailable) -> String {
    match reason {
        HelperUnavailable::RelativeOverride => format!(
            "{HELPER_ENV} is not an absolute path; the helper was not resolved and \
             exec_code is unavailable"
        ),
        HelperUnavailable::MissingSibling => {
            "not installed beside axinite; exec_code is unavailable \
             (install it with `make install` or set AXINITE_MONTY_HELPER to an \
             absolute path)"
                .into()
        }
    }
}

/// Run the probes against an explicit helper.
///
/// Three runs are measured separately: a startup and return with no callback,
/// a permitted tool call whose result the guest returns, and a callback the
/// parent broker must refuse for lack of approval. The middle and last runs
/// exercise the parent-mediated callback path inside whatever installation
/// holds the pair, including the worker image. The refused probe tool must
/// never execute, so the pass line also witnesses a refusal without an effect.
async fn check_monty_with_program(program: HelperProgram) -> CheckResult {
    let path = program.path().display().to_string();
    let (broker, ran) = match denial_broker().await {
        Ok(pair) => pair,
        Err(error) => return CheckResult::Fail(format!("cannot build the probe broker: {error}")),
    };
    let context = JobContext::with_user("doctor", "doctor", "Monty helper diagnostic");

    let startup = match probe_startup(&program, &broker, &context).await {
        Ok(elapsed) => elapsed,
        Err(reason) => return CheckResult::Fail(format!("{path} {reason}")),
    };
    let round_trip = match probe_round_trip(&program, &context).await {
        Ok(elapsed) => elapsed,
        Err(reason) => return CheckResult::Fail(format!("{path} {reason}")),
    };
    let callback = match probe_callback(&program, &broker, &context).await {
        Ok(elapsed) => elapsed,
        Err(reason) => return CheckResult::Fail(format!("{path} {reason}")),
    };
    if ran.load(Ordering::SeqCst) {
        return CheckResult::Fail(format!("{path} ran a tool the broker should have refused"));
    }

    CheckResult::Pass(format!(
        "{path}: startup and return {startup:?}, tool round trip {round_trip:?}, \
         callback denial {callback:?} (tool limit {MAX_DEADLINE:?})"
    ))
}

/// One run with no callback, returning how long it took.
async fn probe_startup(
    program: &HelperProgram,
    broker: &Arc<BrokerContext>,
    context: &JobContext,
) -> Result<std::time::Duration, String> {
    let started = Instant::now();
    let outcome = Supervisor::with_pool(program.clone(), Supervisor::global_permits())
        .run(
            RunRequest {
                run_id: "doctor".to_string(),
                code: "return {'state': {}}".to_string(),
                entrypoint: "main".to_string(),
                params: json!({}),
                state: json!({}),
                limits: RunLimits::default(),
            },
            broker,
            context,
        )
        .await;
    let elapsed = started.elapsed();
    match outcome {
        Ok(_) if elapsed <= MAX_DEADLINE => Ok(elapsed),
        Ok(_) => Err(format!(
            "took {elapsed:?}, beyond the {MAX_DEADLINE:?} tool limit"
        )),
        Err(error) => Err(format!("failed: {error}")),
    }
}

/// One run that calls a permitted tool and returns its result.
///
/// This is the plan's end-to-end path: the guest awaits a selected tool, the
/// parent broker dispatches it through the ordinary policy pipeline, and the
/// guest receives and returns the result. The check compares that result, so
/// a helper or broker that only starts and exits cannot pass.
async fn probe_round_trip(
    program: &HelperProgram,
    context: &JobContext,
) -> Result<std::time::Duration, String> {
    let broker = match round_trip_broker().await {
        Ok(broker) => broker,
        Err(error) => return Err(format!("cannot build the round-trip broker: {error}")),
    };
    let mut job_ctx = context.clone();
    job_ctx.set_monty_broker(broker);
    let started = Instant::now();
    let outcome = NativeTool::execute(
        &ExecCodeTool::with_helper(program.path()),
        json!({
            "code": "answer = await doctor_echo(message='doctor')\n\
                     return {'result': answer, 'state': {}}",
            "allowed_tools": ["doctor_echo"],
        }),
        &job_ctx,
    )
    .await;
    let elapsed = started.elapsed();
    match outcome {
        Ok(output)
            if output.result.get("result") == Some(&json!({"echoed": "doctor"}))
                && elapsed <= MAX_DEADLINE =>
        {
            Ok(elapsed)
        }
        Ok(output) => Err(format!("the tool round trip returned {}", output.result)),
        Err(error) => Err(format!("failed the tool round trip: {error}")),
    }
}

/// One run whose callback the broker must refuse, returning its duration.
///
/// The tool is selected, so the helper forwards the call and the parent's
/// broker decides it; an unselected name would be refused by the helper before
/// the parent saw it and would not exercise mediation at all.
async fn probe_callback(
    program: &HelperProgram,
    broker: &Arc<BrokerContext>,
    context: &JobContext,
) -> Result<std::time::Duration, String> {
    let started = Instant::now();
    let denied = Supervisor::with_pool(program.clone(), Supervisor::global_permits())
        .run(
            RunRequest {
                run_id: "doctor-callback".to_string(),
                code: "await doctor_probe()\nreturn {'state': {}}".to_string(),
                entrypoint: "main".to_string(),
                params: json!({}),
                state: json!({}),
                limits: RunLimits::default(),
            },
            broker,
            context,
        )
        .await;
    let elapsed = started.elapsed();
    match denied {
        Err(RunError::ToolDenied(denial))
            if matches!(denial.code, monty_protocol::DenialCode::ApprovalRequired)
                && elapsed <= MAX_DEADLINE =>
        {
            Ok(elapsed)
        }
        other => Err(format!(
            "did not refuse an approval-required callback: {other:?}"
        )),
    }
}

/// The selected tool whose callback the parent broker must refuse.
///
/// It requires interactive approval, which `exec_code` cannot mediate, so the
/// broker denies it before dispatch. `ran` records any execution and must stay
/// false for the check to pass.
struct ApprovalProbe {
    ran: Arc<AtomicBool>,
}

impl NativeTool for ApprovalProbe {
    fn name(&self) -> &str {
        "doctor_probe"
    }

    fn description(&self) -> &str {
        "Callback mediation probe for the Monty doctor check"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }

    async fn execute(
        &self,
        _params: serde_json::Value,
        _ctx: &JobContext,
    ) -> Result<ToolOutput, ToolError> {
        self.ran.store(true, Ordering::SeqCst);
        Ok(ToolOutput::success(
            json!("probe ran"),
            std::time::Duration::ZERO,
        ))
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Always
    }
}

/// A selected tool the guest may call, echoing the supplied message.
struct EchoProbe;

impl NativeTool for EchoProbe {
    fn name(&self) -> &str {
        "doctor_echo"
    }

    fn description(&self) -> &str {
        "Successful round-trip probe for the Monty doctor check"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {"message": {"type": "string"}},
            "required": ["message"],
            "additionalProperties": false
        })
    }

    async fn execute(
        &self,
        params: serde_json::Value,
        _ctx: &JobContext,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::success(
            json!({"echoed": params.get("message").cloned().unwrap_or_default()}),
            std::time::Duration::ZERO,
        ))
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }
}

/// A broker selecting only the echo tool, for the full `exec_code` path.
async fn round_trip_broker()
-> Result<Arc<BrokerContext>, crate::tools::monty::capabilities::SelectionError> {
    let registry = ToolRegistry::new();
    registry.register_sync(Arc::new(EchoProbe));
    broker_for(registry, &["doctor_echo"]).await
}

/// A broker selecting only the tool whose callback the policy must refuse.
async fn denial_broker()
-> Result<(Arc<BrokerContext>, Arc<AtomicBool>), crate::tools::monty::capabilities::SelectionError>
{
    let ran = Arc::new(AtomicBool::new(false));
    let registry = ToolRegistry::new();
    registry.register_sync(Arc::new(ApprovalProbe {
        ran: Arc::clone(&ran),
    }));
    let broker = broker_for(registry, &["doctor_probe"]).await?;
    Ok((broker, ran))
}

/// Build a broker over `registry` for the named tools.
async fn broker_for(
    registry: ToolRegistry,
    selected: &[&str],
) -> Result<Arc<BrokerContext>, crate::tools::monty::capabilities::SelectionError> {
    let names: Vec<String> = selected.iter().map(|name| (*name).to_string()).collect();
    let services = BrokerServices {
        tools: Arc::new(registry),
        safety: Arc::new(SafetyLayer::new(&SafetyConfig {
            max_output_length: 100_000,
            injection_check_enabled: false,
        })),
        hooks: None,
        policy: CallerPolicy {
            user_id: "doctor".to_string(),
            hook_context: "doctor".to_string(),
            auto_approved: Default::default(),
            permitted: Some(names.iter().cloned().collect()),
        },
    };
    BrokerContext::new(services, &names).await.map(Arc::new)
}

#[cfg(test)]
#[path = "monty_checks_tests.rs"]
mod tests;
