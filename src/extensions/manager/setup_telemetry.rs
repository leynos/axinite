//! Fixed-label setup metrics and failure logging.
//!
//! Labels are bounded to the operation and outcome categories. Extension
//! names, user identifiers, field values, URLs, and error text are never
//! labels, matching the gateway flag telemetry policy.

/// Record one setup event under bounded operation and outcome labels.
pub(super) fn record(operation: &'static str, outcome: &'static str) {
    tracing::debug!(operation, outcome, "endpoint_setup.counter");
    #[cfg(feature = "metrics")]
    metrics::counter!(
        "axinite.endpoint_setup.events",
        "operation" => operation,
        "outcome" => outcome
    )
    .increment(1);
}

/// Record one submission's elapsed time under a bounded outcome label.
pub(super) fn record_duration(outcome: &'static str, elapsed: std::time::Duration) {
    tracing::debug!(
        outcome,
        elapsed_ms = elapsed.as_millis(),
        "endpoint_setup.apply_seconds"
    );
    #[cfg(feature = "metrics")]
    metrics::histogram!("axinite.endpoint_setup.apply_seconds", "outcome" => outcome)
        .record(elapsed.as_secs_f64());
    #[cfg(not(feature = "metrics"))]
    let _ = (outcome, elapsed);
}

/// Log one failure boundary with bounded fields.
pub(super) fn warn_failure(operation: &'static str, extension: &str, field: Option<&str>) {
    match field {
        Some(field) => {
            tracing::warn!(operation, extension, field, "endpoint setup step failed");
        }
        None => {
            tracing::warn!(operation, extension, "endpoint setup step failed");
        }
    }
    record(operation, "failed");
}
