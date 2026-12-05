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
use crate::tools::monty::exec_code::MAX_DEADLINE;
use crate::tools::monty::runner::{HelperProgram, RunError, RunLimits, RunRequest, Supervisor};
use crate::tools::{ApprovalRequirement, NativeTool, ToolError, ToolOutput, ToolRegistry};

use super::CheckResult;

/// Probe the installed helper with one minimal run.
pub(super) async fn check_monty_helper() -> CheckResult {
    check_monty_resolved(HelperProgram::resolve().ok()).await
}

/// The resolution decision, split out so the skip path is testable.
async fn check_monty_resolved(resolved: Option<HelperProgram>) -> CheckResult {
    match resolved {
        Some(program) => check_monty_with_program(program).await,
        None => CheckResult::Skip(
            "not installed beside axinite; exec_code is unavailable \
             (install it with `make install` or set AXINITE_MONTY_HELPER)"
                .into(),
        ),
    }
}

/// Run the probes against an explicit helper.
///
/// Two runs are measured separately: a startup and return with no callback,
/// and a callback the parent broker must refuse for lack of approval. The
/// second exercises the parent-mediated callback path inside whatever
/// installation holds the pair, including the worker image. The probe tool
/// must never execute, so the pass line also witnesses a refusal without an
/// effect.
async fn check_monty_with_program(program: HelperProgram) -> CheckResult {
    let path = program.path().display().to_string();
    let (broker, ran) = match probe_broker().await {
        Ok(pair) => pair,
        Err(error) => return CheckResult::Fail(format!("cannot build the probe broker: {error}")),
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
    if ran.load(Ordering::SeqCst) {
        return CheckResult::Fail(format!("{path} ran a tool the broker should have refused"));
    }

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
    let denied = Supervisor::with_program(program.clone())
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

/// A broker selecting one tool the caller's policy must refuse to run.
async fn probe_broker()
-> Result<(Arc<BrokerContext>, Arc<AtomicBool>), crate::tools::monty::capabilities::SelectionError>
{
    let ran = Arc::new(AtomicBool::new(false));
    let registry = ToolRegistry::new();
    registry.register_sync(Arc::new(ApprovalProbe {
        ran: Arc::clone(&ran),
    }));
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
            permitted: Some(["doctor_probe".to_string()].into_iter().collect()),
        },
    };
    let broker = BrokerContext::new(services, &["doctor_probe".to_string()]).await?;
    Ok((Arc::new(broker), ran))
}

#[cfg(test)]
mod tests {
    //! Every outcome is observable without depending on an installed helper.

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

    #[tokio::test]
    async fn an_unresolvable_helper_is_skipped() {
        let result = check_monty_resolved(None).await;
        assert!(
            matches!(&result, CheckResult::Skip(message) if message.contains("not installed")),
            "an unresolvable helper must be skipped"
        );
    }

    /// A protocol-speaking stub stands in for the helper.
    ///
    /// The first run completes and the second denies its callback, which is
    /// exactly what the two probes require. The stub keeps stdin open so the
    /// supervisor's `StartRun` write cannot race its exit.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_reachable_helper_passes_both_probes() {
        use monty_protocol::{DenialCode, HelperToParent, Terminal, TerminalOutcome};

        let directory = tempfile::tempdir().expect("temp dir");
        write_frames(
            &directory.path().join("first.frames"),
            &[
                monty_protocol::hello(),
                HelperToParent::Terminal(Terminal {
                    run_id: "doctor".to_string(),
                    outcome: TerminalOutcome::Completed {
                        result: serde_json::Value::Null,
                        state: serde_json::json!({}),
                    },
                }),
            ],
        );
        write_frames(
            &directory.path().join("second.frames"),
            &[
                monty_protocol::hello(),
                HelperToParent::Terminal(Terminal {
                    run_id: "doctor-callback".to_string(),
                    outcome: TerminalOutcome::ToolError {
                        code: DenialCode::ApprovalRequired,
                        message: "approval required".to_string(),
                    },
                }),
            ],
        );
        let script = directory.path().join("stub-helper.sh");
        ambient_fs::write(
            &script,
            "#!/bin/sh\n\
             dir=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\n\
             n=$(cat \"$dir/count\" 2>/dev/null || echo 0)\n\
             n=$((n + 1))\n\
             printf '%s\\n' \"$n\" > \"$dir/count\"\n\
             if [ \"$n\" -le 1 ]; then cat \"$dir/first.frames\"; \
             else cat \"$dir/second.frames\"; fi\n\
             cat >/dev/null\n",
        )
        .expect("write stub");
        ambient_fs::set_permissions(&script, ambient_fs::Permissions::from_mode(0o755))
            .expect("make stub executable");

        let result = check_monty_with_program(HelperProgram::at(script)).await;
        assert!(
            matches!(result, CheckResult::Pass(_)),
            "a reachable helper must pass"
        );
    }

    #[cfg(unix)]
    fn write_frames(path: &std::path::Path, messages: &[monty_protocol::HelperToParent]) {
        let mut bytes = Vec::new();
        for message in messages {
            bytes.extend(monty_protocol::encode_frame(message).expect("encode"));
        }
        ambient_fs::write(path, bytes).expect("write frames");
    }
}
