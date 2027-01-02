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
