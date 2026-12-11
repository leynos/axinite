//! Deferred-preflight tests.

use super::*;

/// Record the test tool as advertised for `request_id`.
async fn advertise_deferred(agent: &Agent, request_id: uuid::Uuid) {
    let tool = agent
        .tools()
        .get("deferred_tool")
        .await
        .expect("the test tool is registered");
    let mut advertised = std::collections::HashMap::new();
    advertised.insert("deferred_tool".to_string(), tool);
    agent.advertised().remember(request_id, advertised);
}

/// A pending approval carrying the advertised ceiling for a preflight test.
fn preflight_pending(
    request_id: uuid::Uuid,
    permitted: &[&str],
) -> crate::agent::session::PendingApproval {
    crate::agent::session::PendingApproval {
        request_id,
        tool_name: "exec_code".to_string(),
        parameters: serde_json::json!({}),
        display_parameters: serde_json::json!({}),
        description: "exec_code".to_string(),
        tool_call_id: "call-1".to_string(),
        context_messages: Vec::new(),
        deferred_tool_calls: Vec::new(),
        user_timezone: None,
        permitted_tools: permitted.iter().map(|name| (*name).to_string()).collect(),
        auto_approved_tools: Vec::new(),
    }
}

#[rstest]
#[tokio::test]
async fn preflight_deferred_tools_applies_hook_parameter_rewrites(
    approval_message: IncomingMessage,
) {
    let agent = make_test_agent(Arc::new(MutateDeferredHook)).await;
    let scope = make_scope(&approval_message);
    let deferred = vec![crate::llm::ToolCall {
        id: "call-1".to_string(),
        name: "deferred_tool".to_string(),
        arguments: serde_json::json!({ "value": "original" }),
    }];

    let request_id = uuid::Uuid::new_v4();
    advertise_deferred(&agent, request_id).await;
    let pending = preflight_pending(request_id, &["deferred_tool"]);
    let (preflight, runnable, approval_needed) = agent
        .preflight_deferred_tools(&scope, &deferred, &pending)
        .await;

    assert!(
        approval_needed.is_none(),
        "hook-mutated deferred tool should remain runnable"
    );
    assert_eq!(runnable.len(), 1, "expected one runnable deferred tool");
    assert_eq!(
        runnable[0].arguments["value"],
        serde_json::json!("mutated"),
        "deferred preflight should execute with hook-mutated arguments"
    );

    let (recorded_tc, recorded_outcome) = preflight
        .first()
        .expect("preflight should record the runnable deferred tool");
    assert_eq!(
        recorded_tc.arguments["value"],
        serde_json::json!("mutated"),
        "preflight record should keep the hook-mutated arguments"
    );
    assert!(
        matches!(recorded_outcome, DeferredPreflightOutcome::Runnable),
        "expected runnable preflight outcome after hook mutation"
    );
}

#[rstest]
#[tokio::test]
async fn preflight_deferred_tools_blocks_hook_rejections(approval_message: IncomingMessage) {
    let agent = make_test_agent(Arc::new(RejectDeferredHook)).await;
    let scope = make_scope(&approval_message);
    let deferred = vec![crate::llm::ToolCall {
        id: "call-1".to_string(),
        name: "deferred_tool".to_string(),
        arguments: serde_json::json!({ "value": "original" }),
    }];

    let request_id = uuid::Uuid::new_v4();
    advertise_deferred(&agent, request_id).await;
    let pending = preflight_pending(request_id, &["deferred_tool"]);
    let (preflight, runnable, approval_needed) = agent
        .preflight_deferred_tools(&scope, &deferred, &pending)
        .await;

    assert!(
        runnable.is_empty(),
        "rejected deferred tool should not enter the runnable batch"
    );
    assert!(
        approval_needed.is_none(),
        "hook rejection should stop before approval gating"
    );

    let (recorded_tc, recorded_outcome) = preflight
        .first()
        .expect("preflight should record the rejected deferred tool");
    assert_eq!(
        recorded_tc.arguments["value"],
        serde_json::json!("original"),
        "rejected tool should retain its original arguments"
    );
    match recorded_outcome {
        DeferredPreflightOutcome::Rejected(message) => assert!(
            message.contains("blocked by test"),
            "rejection should preserve the hook-provided reason"
        ),
        DeferredPreflightOutcome::Runnable => {
            panic!("expected rejected preflight outcome for hook-blocked tool")
        }
    }
}

/// A deferred call outside the advertised ceiling must not run.
///
/// `deferred_tool` is registered and needs no approval, so only the
/// supplied snapshot can refuse it. Riding behind an earlier approval must
/// not widen what the caller was offered.
#[rstest]
#[tokio::test]
async fn preflight_deferred_tools_refuses_a_name_outside_the_ceiling(
    approval_message: IncomingMessage,
) {
    let agent = make_test_agent(Arc::new(MutateDeferredHook)).await;
    let scope = make_scope(&approval_message);
    let deferred = vec![crate::llm::ToolCall {
        id: "call-1".to_string(),
        name: "deferred_tool".to_string(),
        arguments: serde_json::json!({ "value": "original" }),
    }];

    let request_id = uuid::Uuid::new_v4();
    let pending = preflight_pending(request_id, &[]);
    let (preflight, runnable, approval_needed) = agent
        .preflight_deferred_tools(&scope, &deferred, &pending)
        .await;

    assert!(
        runnable.is_empty(),
        "an unadvertised deferred call must not become runnable"
    );
    assert!(
        approval_needed.is_none(),
        "an unadvertised call is refused, not escalated for approval"
    );
    let (_, outcome) = preflight.first().expect("the refusal should be recorded");
    match outcome {
        DeferredPreflightOutcome::Rejected(message) => assert!(
            message.contains("was not advertised"),
            "expected an advertisement refusal, got {message:?}"
        ),
        DeferredPreflightOutcome::Runnable => {
            panic!("expected the unadvertised call to be rejected")
        }
    }
}
