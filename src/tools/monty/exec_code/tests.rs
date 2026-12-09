//! Unit tests for the `exec_code` tool surface.

use super::*;

#[test]
fn the_default_entrypoint_is_accepted() {
    let request = ExecCodeTool::new()
        .parse(&json!({"code": "return {'state': {}}", "allowed_tools": []}))
        .expect("the default entrypoint is valid");
    assert_eq!(request.entrypoint, "main");
}

#[test]
fn wrapper_reserved_entrypoints_are_rejected() {
    for entrypoint in ["params", "state", "__axinite_call__"] {
        let Err(error) = ExecCodeTool::new().parse(&json!({
            "code": "return {'state': {}}",
            "allowed_tools": [],
            "entrypoint": entrypoint
        })) else {
            panic!("{entrypoint} must be rejected as an entrypoint");
        };
        assert!(
            matches!(error, ToolError::InvalidParameters(_)),
            "{error:?}"
        );
    }
}

#[test]
fn a_supplied_non_string_entrypoint_is_rejected() {
    let Err(error) = ExecCodeTool::new().parse(&json!({
        "code": "return {'state': {}}",
        "allowed_tools": [],
        "entrypoint": 42
    })) else {
        panic!("a non-string entrypoint must not default to `main`");
    };
    assert!(
        matches!(error, ToolError::InvalidParameters(ref message) if message.contains("entrypoint")),
        "{error:?}"
    );
}

#[test]
fn explicit_null_params_and_state_are_accepted() {
    let request = ExecCodeTool::new()
        .parse(&json!({
            "code": "return {'state': {}}",
            "allowed_tools": [],
            "params": null,
            "state": null
        }))
        .expect("null means no inputs");
    assert_eq!(request.inputs, json!({}));
    assert_eq!(request.state, json!({}));
}

#[test]
fn the_advertised_schema_accepts_null_params_and_state() {
    let schema = ExecCodeTool::new().parameters_schema();
    monty_protocol::validate_schema(&schema).expect("the advertised schema is valid");
    monty_protocol::validate_arguments(
        &schema,
        &json!({
            "code": "return {'state': {}}",
            "allowed_tools": [],
            "params": null,
            "state": null
        }),
    )
    .expect("a client validating against the schema must accept null");
}

#[test]
fn a_failed_callback_is_an_execution_failure() {
    let denied = RunError::ToolDenied(BrokerDenial::new(
        monty_protocol::DenialCode::ToolFailed,
        "the upstream service failed",
    ));
    assert!(
        matches!(run_error(denied), ToolError::ExecutionFailed(message) if message.contains("the upstream service failed"))
    );

    let refused = RunError::ToolDenied(BrokerDenial::new(
        monty_protocol::DenialCode::PolicyDenied,
        "the caller refused it",
    ));
    assert!(matches!(run_error(refused), ToolError::NotAuthorized(_)));
}

#[test]
fn an_oversized_request_is_invalid_input() {
    assert!(matches!(
        run_error(RunError::RequestTooLarge),
        ToolError::InvalidParameters(_)
    ));
}

#[test]
fn a_long_sensitive_value_is_replaced_in_the_error() {
    let sensitive = sensitive_fragments(&json!({
        "params": {"token": "SENTINEL-TOKEN-7f3c9a1e"}
    }));
    let error = scrub_run_error(
        RunError::ScriptError("ValueError: SENTINEL-TOKEN-7f3c9a1e".to_string()),
        &sensitive,
    );

    let ToolError::ExecutionFailed(message) = error else {
        panic!("the error class must not change: {error:?}");
    };
    assert!(!message.contains("SENTINEL"), "{message}");
    assert!(message.contains("[REDACTED]"), "{message}");
    assert!(message.contains("ValueError"), "{message}");
}

#[test]
fn a_short_sensitive_value_withholds_the_error_text() {
    let sensitive = sensitive_fragments(&json!({"params": {"token": "xQ7"}}));
    let error = scrub_run_error(
        RunError::ScriptError("ValueError: xQ7".to_string()),
        &sensitive,
    );

    let ToolError::ExecutionFailed(message) = error else {
        panic!("the error class must not change: {error:?}");
    };
    assert!(!message.contains("xQ7"), "{message}");
    assert!(!message.contains("ValueError"), "{message}");
    assert!(message.contains("withheld"), "{message}");
}

#[test]
fn a_post_dispatch_failure_keeps_its_warning_when_withholding() {
    let sensitive = sensitive_fragments(&json!({"params": {"count": 42}}));
    let error = scrub_run_error(
        RunError::PostDispatchFailure("the result exceeded the frame limit".to_string()),
        &sensitive,
    );

    let ToolError::ExecutionFailed(message) = error else {
        panic!("the error class must not change: {error:?}");
    };
    assert!(
        message.contains("tool callback ran"),
        "the post-dispatch warning must survive withholding: {message}"
    );
    assert!(message.contains("withheld"), "{message}");
    assert!(!message.contains("exceeded the frame limit"), "{message}");
}

#[test]
fn an_unknown_limit_key_is_rejected() {
    let Err(error) = ExecCodeTool::new().parse(&serde_json::json!({
        "code": "return {'state': {}}",
        "allowed_tools": [],
        "limits": {"deadline_millis": 1}
    })) else {
        panic!("an unknown limit key must not be silently ignored");
    };
    assert!(
        matches!(&error, ToolError::InvalidParameters(message) if message.contains("deadline_millis")),
        "{error:?}"
    );
}

#[test]
fn a_diagnostic_truncated_inside_a_sensitive_value_is_withheld() {
    let sensitive = vec!["A".repeat(crate::tools::monty::MAX_DIAGNOSTIC_BYTES + 1)];
    let cut = format!(
        "{}{}",
        "A".repeat(crate::tools::monty::MAX_DIAGNOSTIC_BYTES),
        crate::tools::monty::TRUNCATION_MARKER
    );
    let error = scrub_run_error(RunError::ScriptError(cut), &sensitive);

    let ToolError::ExecutionFailed(message) = error else {
        panic!("the error class must not change: {error:?}");
    };
    assert!(message.contains("withheld"), "{message}");
    assert!(
        !message.contains("AAAAAAAAAAAAAAAA"),
        "the truncated value leaked: {message}"
    );
}

#[test]
fn a_sensitive_value_cannot_replace_the_post_dispatch_warning() {
    let sensitive = vec!["a tool callback ran but its result could not be returned".to_string()];
    let error = scrub_run_error(
        RunError::PostDispatchFailure("the result exceeded the frame limit".to_string()),
        &sensitive,
    );

    let ToolError::ExecutionFailed(message) = error else {
        panic!("the error class must not change: {error:?}");
    };
    assert!(
        message.contains("a tool callback ran but its result could not be returned"),
        "the fixed warning must survive: {message}"
    );
    assert!(!message.contains("[REDACTED]: "), "{message}");
}

#[test]
fn the_limit_boundaries_are_enforced() {
    let tool = ExecCodeTool::new();
    let accepted = json!({
        "code": "return {'state': {}}",
        "allowed_tools": [],
        "limits": {
            "deadline_ms": 300_000,
            "max_memory_bytes": 67_108_864,
            "max_recursion_depth": 256
        }
    });
    tool.parse(&accepted)
        .expect("the documented ceilings are accepted");

    for (key, value) in [
        ("deadline_ms", 300_001_u64),
        ("max_memory_bytes", 67_108_865),
        ("max_recursion_depth", 257),
        ("deadline_ms", 0),
        ("max_memory_bytes", 0),
        ("max_recursion_depth", 0),
    ] {
        let mut limits = serde_json::Map::new();
        limits.insert(key.to_string(), json!(value));
        let request = json!({
            "code": "return {'state': {}}",
            "allowed_tools": [],
            "limits": limits
        });
        let error = match tool.parse(&request) {
            Err(error) => error,
            Ok(_) => panic!("{key}={value} must be refused"),
        };
        assert!(
            matches!(&error, ToolError::InvalidParameters(message)
                if message.contains(&format!("limits.{key}"))),
            "{key}={value}: {error:?}"
        );
    }
}

async fn empty_authority_context() -> JobContext {
    use crate::tools::monty::broker::{BrokerServices, CallerPolicy};

    let services = BrokerServices {
        tools: Arc::new(crate::tools::ToolRegistry::new()),
        safety: Arc::new(crate::safety::SafetyLayer::new(
            &crate::config::SafetyConfig {
                max_output_length: 100_000,
                injection_check_enabled: false,
            },
        )),
        hooks: None,
        policy: CallerPolicy {
            user_id: "test".to_string(),
            hook_context: "test".to_string(),
            auto_approved: Default::default(),
            permitted: Default::default(),
        },
    };
    let broker = BrokerContext::new(services, &[])
        .await
        .expect("an empty broker is valid");
    let mut ctx = JobContext::default();
    ctx.set_monty_broker(Arc::new(broker));
    ctx
}

#[tokio::test]
async fn an_unavailable_helper_reports_its_reason() {
    for (reason, fragment) in [
        (
            crate::tools::monty::runner::HelperUnavailable::RelativeOverride,
            "absolute",
        ),
        (
            crate::tools::monty::runner::HelperUnavailable::MissingSibling,
            "beside",
        ),
    ] {
        let ctx = empty_authority_context().await;
        let tool = ExecCodeTool::with_dependencies(
            Err(reason),
            Arc::new(tokio::sync::Semaphore::new(1)),
            None,
        );

        let error = NativeTool::execute(
            &tool,
            json!({"code": "return {'state': {}}", "allowed_tools": []}),
            &ctx,
        )
        .await
        .expect_err("the helper is unavailable");

        assert!(
            matches!(&error, ToolError::ExecutionFailed(message) if message.contains(fragment)),
            "{reason:?}: {error:?}"
        );
    }
}

#[tokio::test]
async fn a_foreign_authority_is_refused() {
    struct Foreign;

    let ctx = JobContext {
        authority: crate::context::ToolAuthority::new(Arc::new(Foreign)),
        ..JobContext::default()
    };
    let tool = ExecCodeTool::with_helper("/nonexistent/axinite-monty-helper");

    let error = NativeTool::execute(
        &tool,
        json!({"code": "return {'state': {}}", "allowed_tools": []}),
        &ctx,
    )
    .await
    .expect_err("a foreign authority must be refused");

    assert!(matches!(error, ToolError::NotAuthorized(_)), "{error:?}");
}

/// Withholding a post-dispatch detail keeps its trusted denial code.
///
/// A short sensitive value forbids scrubbing the detail, but the code is
/// structured metadata and must survive so callers can distinguish failures.
#[test]
fn a_short_sensitive_value_keeps_the_denial_code() {
    let error = RunError::PostDispatchFailure("tool_failed: secret detail".to_string());

    let mapped = super::scrub::scrub_run_error(error, &["42".to_string()]);
    let message = mapped.to_string();

    assert!(message.contains("tool_failed"), "{message}");
    assert!(
        message.contains("a tool callback ran but its result could not be returned"),
        "{message}"
    );
    assert!(!message.contains("secret detail"), "{message}");
}

/// A sensitive value spanning the denial prefix is withheld, not rebuilt.
///
/// Reattaching the trusted code to the scrubbed detail would reconstruct a
/// value such as `tool_failed: S3CR3T`, so the detail is withheld.
#[test]
fn a_sensitive_value_spanning_the_denial_prefix_is_withheld() {
    let error = RunError::PostDispatchFailure("tool_failed: S3CR3T".to_string());

    let mapped = super::scrub::scrub_run_error(error, &["tool_failed: S3CR3T".to_string()]);
    let message = mapped.to_string();

    assert!(message.contains("tool_failed"), "{message}");
    assert!(message.contains("withheld"), "{message}");
    assert!(!message.contains("S3CR3T"), "{message}");
}

/// A value that spans the prefix and repeats in the body is withheld.
///
/// Scrubbing the body occurrence and reattaching the code would reconstruct
/// the first occurrence, so the whole detail is withheld.
#[test]
fn a_value_spanning_and_repeating_in_the_body_is_withheld() {
    let error =
        RunError::PostDispatchFailure("tool_failed: S3CR3T tool_failed: S3CR3T".to_string());

    let mapped = super::scrub::scrub_run_error(error, &["tool_failed: S3CR3T".to_string()]);
    let message = mapped.to_string();

    assert!(message.contains("tool_failed"), "{message}");
    assert!(message.contains("withheld"), "{message}");
    assert!(!message.contains("S3CR3T"), "{message}");
}

/// A value spanning the fixed warning and the detail is withheld.
///
/// The assembled message, including the fixed effect warning, can
/// reconstruct a sensitive value even when the prefix and body alone do not.
#[test]
fn a_value_spanning_the_warning_boundary_is_withheld() {
    let error = RunError::PostDispatchFailure("tool_failed: S3CR3T".to_string());
    let sensitive = vec!["returned: tool_failed: S3CR3T".to_string()];

    let mapped = super::scrub::scrub_run_error(error, &sensitive);
    let message = mapped.to_string();

    assert!(
        message.contains("a tool callback ran but its result could not be returned"),
        "{message}"
    );
    assert!(message.contains("tool_failed"), "{message}");
    assert!(message.contains("withheld"), "{message}");
    assert!(
        !message.contains("returned: tool_failed: S3CR3T"),
        "{message}"
    );
}
