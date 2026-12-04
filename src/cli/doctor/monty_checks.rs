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
use crate::tools::monty::runner::{HelperProgram, RunLimits, RunRequest, Supervisor};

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

/// Run the probe against an explicit helper.
async fn check_monty_with_program(program: HelperProgram) -> CheckResult {
    let path = program.path().display().to_string();
    let broker = match empty_broker().await {
        Ok(broker) => broker,
        Err(error) => return CheckResult::Fail(format!("cannot build an empty broker: {error}")),
    };
    let context = JobContext::with_user("doctor", "doctor", "Monty helper diagnostic");
    let started = Instant::now();
    let outcome = Supervisor::with_program(program)
        .run(
            RunRequest {
                run_id: "doctor".to_string(),
                code: "return {'state': {}}".to_string(),
                entrypoint: "main".to_string(),
                params: json!({}),
                state: json!({}),
                limits: RunLimits::default(),
            },
            &broker,
            &context,
        )
        .await;
    let elapsed = started.elapsed();

    match outcome {
        Ok(_) if elapsed <= MAX_DEADLINE => CheckResult::Pass(format!(
            "{path} completed one round trip in {elapsed:?} (tool limit {MAX_DEADLINE:?})"
        )),
        Ok(_) => CheckResult::Fail(format!(
            "{path} took {elapsed:?}, beyond the {MAX_DEADLINE:?} tool limit"
        )),
        Err(error) => CheckResult::Fail(format!("{path} failed: {error}")),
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
