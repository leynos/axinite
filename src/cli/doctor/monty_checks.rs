//! Monty `exec_code` diagnostic check.
//!
//! Reports whether the helper resolves beside the running binary and completes
//! one trivial run. The resolution rule and the supervisor path are the ones
//! `exec_code` uses, so a staged release or a worker image can be checked in
//! place without injecting an override.

use std::sync::Arc;
use std::time::Instant;

use serde_json::json;

use crate::config::SafetyConfig;
use crate::context::JobContext;
use crate::safety::SafetyLayer;
use crate::tools::ToolRegistry;
use crate::tools::monty::broker::{BrokerContext, BrokerServices, CallerPolicy};
use crate::tools::monty::exec_code::MAX_DEADLINE;
use crate::tools::monty::runner::{HelperProgram, RunError, RunLimits, RunRequest, Supervisor};

use super::CheckResult;

/// Probe the installed helper with one minimal run.
pub(super) async fn check_monty_helper() -> CheckResult {
    match HelperProgram::resolve() {
        Ok(program) => check_monty_with_program(program).await,
        Err(_) => CheckResult::Skip(
            "not installed beside axinite; exec_code is unavailable \
             (install it with `make install` or set AXINITE_MONTY_HELPER)"
                .into(),
        ),
    }
}

/// Run the probes against an explicit helper.
///
/// Two runs are measured separately: a startup and return with no callback,
/// and a callback the empty broker must deny. The second exercises the
/// parent-mediated callback path inside whatever installation holds the pair,
/// including the worker image.
async fn check_monty_with_program(program: HelperProgram) -> CheckResult {
    let path = program.path().display().to_string();
    let broker = match empty_broker().await {
        Ok(broker) => broker,
        Err(error) => return CheckResult::Fail(format!("cannot build an empty broker: {error}")),
    };
    let context = JobContext::with_user("doctor", "doctor", "Monty helper diagnostic");

    let startup = match probe_startup(&program, &broker, &context).await {
        Ok(elapsed) => elapsed,
        Err(reason) => return CheckResult::Fail(format!("{path} {reason}")),
    };
    let callback = match probe_callback(&program, &broker, &context).await {
        Ok(elapsed) => elapsed,
        Err(reason) => return CheckResult::Fail(format!("{path} {reason}")),
    };

    CheckResult::Pass(format!(
        "{path}: startup and return {startup:?}, callback denial {callback:?} \
         (tool limit {MAX_DEADLINE:?})"
    ))
}

/// One run with no callback, returning how long it took.
async fn probe_startup(
    program: &HelperProgram,
    broker: &Arc<BrokerContext>,
    context: &JobContext,
) -> Result<std::time::Duration, String> {
    let started = Instant::now();
    let outcome = Supervisor::with_program(program.clone())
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

/// One run whose callback the empty broker must deny, returning its duration.
async fn probe_callback(
    program: &HelperProgram,
    broker: &Arc<BrokerContext>,
    context: &JobContext,
) -> Result<std::time::Duration, String> {
    let started = Instant::now();
    let denied = Supervisor::with_program(program.clone())
        .run(
            RunRequest {
                run_id: "doctor-callback".to_string(),
                code: "await ghost()\nreturn {'state': {}}".to_string(),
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
            if matches!(denial.code, monty_protocol::DenialCode::NotAllowed)
                && elapsed <= MAX_DEADLINE =>
        {
            Ok(elapsed)
        }
        other => Err(format!("did not deny an unselected callback: {other:?}")),
    }
}

/// A broker that authorizes nothing, for a run that makes no callbacks.
async fn empty_broker()
-> Result<Arc<BrokerContext>, crate::tools::monty::capabilities::SelectionError> {
    let services = BrokerServices {
        tools: Arc::new(ToolRegistry::new()),
        safety: Arc::new(SafetyLayer::new(&SafetyConfig {
            max_output_length: 100_000,
            injection_check_enabled: false,
        })),
        hooks: None,
        policy: CallerPolicy {
            user_id: "doctor".to_string(),
            hook_context: "doctor".to_string(),
            auto_approved: Default::default(),
            permitted: Some(Default::default()),
        },
    };
    BrokerContext::new(services, &[]).await.map(Arc::new)
}

#[cfg(test)]
mod tests {
    //! The failure path is observable without a working helper.

    use super::*;

    #[tokio::test]
    async fn an_unrunnable_helper_fails_the_check() {
        let result =
            check_monty_with_program(HelperProgram::at("/nonexistent/axinite-monty-helper")).await;
        assert!(
            matches!(result, CheckResult::Fail(message) if message.contains("failed")),
            "a helper that cannot start must fail the check"
        );
    }
}
