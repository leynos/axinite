//! Stable, payload-free operational signals for Monty runs.
//!
//! Only bounded category names reach metric labels. A run id appears in the
//! structured log that identifies one record, never in a metric, where it
//! would multiply series. Guest text, tool arguments and error messages are
//! never recorded here: the guest's own error text may contain caller data
//! until `exec_code` has scrubbed it, and the runner sits below that point.

use std::time::Duration;

use monty_protocol::DenialCode;

use super::runner::{RunError, RunOutcome};

/// The bounded outcome category recorded for one finished run.
fn outcome_label(result: &Result<RunOutcome, RunError>) -> &'static str {
    match result {
        Ok(_) => "completed",
        Err(RunError::HelperUnavailable) => "helper_unavailable",
        Err(RunError::Overloaded) => "overloaded",
        Err(RunError::Spawn(_)) => "spawn_failed",
        Err(RunError::RuntimeCrash(_)) => "runtime_crash",
        Err(RunError::ScriptError(_)) => "script_error",
        Err(RunError::ToolDenied(_)) => "tool_denied",
        Err(RunError::ResourceLimitExceeded(_)) => "resource_limit",
        Err(RunError::Timeout) => "timeout",
        Err(RunError::RequestTooLarge) => "request_too_large",
        Err(RunError::InvalidLimit) => "invalid_limit",
        Err(RunError::PostDispatchFailure(_)) => "post_dispatch_failure",
    }
}

/// The bounded label for a denial code.
fn denial_label(code: DenialCode) -> &'static str {
    match code {
        DenialCode::NotAllowed => "not_allowed",
        DenialCode::ApprovalRequired => "approval_required",
        DenialCode::PolicyDenied => "policy_denied",
        DenialCode::ToolFailed => "tool_failed",
        DenialCode::ContractError => "contract_error",
        DenialCode::RecursionDenied => "recursion_denied",
        DenialCode::BrokerUnavailable => "broker_unavailable",
    }
}

/// Record one finished run and its duration.
///
/// Every variant is logged: the requested failure categories at `warn` or
/// `error`, expected guest outcomes at `info`, and success at `debug`.
pub(crate) fn run_finished(run_id: &str, elapsed: Duration, result: &Result<RunOutcome, RunError>) {
    let outcome = outcome_label(result);
    let elapsed_ms = elapsed.as_millis();
    match result {
        Ok(_) => tracing::debug!(
            operation = "monty.run",
            run_id,
            outcome,
            elapsed_ms,
            "Monty run completed"
        ),
        Err(RunError::RuntimeCrash(_) | RunError::PostDispatchFailure(_)) => tracing::error!(
            operation = "monty.run",
            run_id,
            outcome,
            elapsed_ms,
            "Monty run failed"
        ),
        Err(RunError::ScriptError(_) | RunError::ToolDenied(_)) => tracing::info!(
            operation = "monty.run",
            run_id,
            outcome,
            elapsed_ms,
            "Monty run failed"
        ),
        Err(_) => tracing::warn!(
            operation = "monty.run",
            run_id,
            outcome,
            elapsed_ms,
            "Monty run failed"
        ),
    }

    #[cfg(feature = "metrics")]
    {
        metrics::counter!("axinite.monty.runs", "outcome" => outcome).increment(1);
        metrics::histogram!("axinite.monty.run_duration_ms", "outcome" => outcome)
            .record(elapsed.as_secs_f64() * 1_000.0);
        if matches!(result, Err(RunError::Overloaded)) {
            metrics::counter!("axinite.monty.admission_rejections").increment(1);
        }
    }
}

/// Record one refused guest callback.
///
/// `tool` names the requested tool in the log record; the metric labels only
/// the denial code, because a tool name is not a bounded label set.
pub(crate) fn broker_denied(tool: &str, code: DenialCode, call_index: usize) {
    let denial = denial_label(code);
    tracing::info!(
        operation = "monty.broker",
        tool,
        denial,
        call_index,
        "Monty callback denied"
    );
    #[cfg(feature = "metrics")]
    metrics::counter!("axinite.monty.broker_denials", "code" => denial).increment(1);
}
