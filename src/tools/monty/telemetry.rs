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
/// The guest chooses the requested name, so an unselected name is replaced by
/// a fixed placeholder: the guest must not be able to write arbitrary text
/// into the host's logs. A selected name comes from the caller's registry and
/// is safe to record. The metric labels only the denial code, because a tool
/// name is not a bounded label set.
pub(crate) fn broker_denied(tool: Option<&str>, code: DenialCode, call_index: usize) {
    let denial = denial_label(code);
    match tool {
        Some(tool) => tracing::info!(
            operation = "monty.broker",
            tool,
            denial,
            call_index,
            "Monty callback denied"
        ),
        None => tracing::info!(
            operation = "monty.broker",
            tool = "<unselected>",
            denial,
            call_index,
            "Monty callback denied"
        ),
    }
    #[cfg(feature = "metrics")]
    metrics::counter!("axinite.monty.broker_denials", "code" => denial).increment(1);
}

/// The production observer: structured logs plus optional metrics.
pub(crate) struct TelemetryObserver;

impl super::runner::RunObserver for TelemetryObserver {
    fn finished(
        &self,
        run_id: &str,
        elapsed: std::time::Duration,
        result: &Result<RunOutcome, RunError>,
    ) {
        run_finished(run_id, elapsed, result);
    }
}

/// The observer the composition roots attach.
pub(crate) fn observer() -> std::sync::Arc<dyn super::runner::RunObserver> {
    std::sync::Arc::new(TelemetryObserver)
}

#[cfg(test)]
mod tests {
    //! Every label is bounded, and no guest text reaches a recorded field.

    use super::*;

    fn completed() -> Result<RunOutcome, RunError> {
        Ok(RunOutcome {
            result: serde_json::Value::Null,
            state: serde_json::json!({}),
            output: String::new(),
        })
    }

    #[test]
    fn every_outcome_has_a_stable_label() {
        assert_eq!(outcome_label(&completed()), "completed");
        let cases = [
            (RunError::HelperUnavailable, "helper_unavailable"),
            (RunError::Overloaded, "overloaded"),
            (
                RunError::Spawn(std::io::Error::other("denied")),
                "spawn_failed",
            ),
            (RunError::RuntimeCrash("boom".into()), "runtime_crash"),
            (RunError::ScriptError("boom".into()), "script_error"),
            (
                RunError::ToolDenied(crate::tools::monty::broker::BrokerDenial::new(
                    DenialCode::NotAllowed,
                    "refused",
                )),
                "tool_denied",
            ),
            (
                RunError::ResourceLimitExceeded("boom".into()),
                "resource_limit",
            ),
            (RunError::Timeout, "timeout"),
            (RunError::RequestTooLarge, "request_too_large"),
            (RunError::InvalidLimit, "invalid_limit"),
            (
                RunError::PostDispatchFailure("boom".into()),
                "post_dispatch_failure",
            ),
        ];
        for (error, label) in cases {
            assert_eq!(outcome_label(&Err(error)), label);
        }
    }

    #[test]
    fn every_denial_code_has_a_stable_label() {
        for (code, label) in [
            (DenialCode::NotAllowed, "not_allowed"),
            (DenialCode::ApprovalRequired, "approval_required"),
            (DenialCode::PolicyDenied, "policy_denied"),
            (DenialCode::ToolFailed, "tool_failed"),
            (DenialCode::ContractError, "contract_error"),
            (DenialCode::RecursionDenied, "recursion_denied"),
            (DenialCode::BrokerUnavailable, "broker_unavailable"),
        ] {
            assert_eq!(denial_label(code), label);
        }
    }

    #[tokio::test]
    #[tracing_test::traced_test]
    async fn guest_text_never_reaches_a_field() {
        let error: Result<RunOutcome, RunError> =
            Err(RunError::ScriptError("SENTINEL-TOKEN-7f3c9a1e".into()));
        run_finished("run-1", std::time::Duration::from_millis(5), &error);
        assert!(!logs_contain("SENTINEL-TOKEN-7f3c9a1e"));
        assert!(logs_contain("script_error"));
        assert!(logs_contain("Monty run failed"));
    }

    #[tokio::test]
    #[tracing_test::traced_test]
    async fn run_finished_uses_the_severity_the_outcome_deserves() {
        let warn: Result<RunOutcome, RunError> = Err(RunError::Timeout);
        run_finished("run-warn", std::time::Duration::ZERO, &warn);
        let error: Result<RunOutcome, RunError> = Err(RunError::RuntimeCrash("boom".into()));
        run_finished("run-error", std::time::Duration::ZERO, &error);
        let info: Result<RunOutcome, RunError> = Err(RunError::ScriptError("boom".into()));
        run_finished("run-info", std::time::Duration::ZERO, &info);

        logs_assert(|lines| {
            if !lines
                .iter()
                .any(|line| line.contains("WARN") && line.contains("run-warn"))
            {
                return Err("a timeout should log at warn".to_string());
            }
            if !lines
                .iter()
                .any(|line| line.contains("ERROR") && line.contains("run-error"))
            {
                return Err("a runtime crash should log at error".to_string());
            }
            if !lines
                .iter()
                .any(|line| line.contains("INFO") && line.contains("run-info"))
            {
                return Err("a script error should log at info".to_string());
            }
            Ok(())
        });
    }
}
