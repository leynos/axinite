//! Identity-snapshot admission tests.
//!
//! A name alone does not identify a tool: these tests prove admission is
//! against the implementations the loop advertised, and that a replaced or
//! late-registered implementation is refused before execution.

use super::*;

struct ExecCodeStub;

impl Tool for ExecCodeStub {
    fn name(&self) -> &str {
        "exec_code"
    }

    fn description(&self) -> &str {
        "stand-in entrypoint"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type": "object", "properties": {}})
    }

    fn execute<'a>(
        &'a self,
        _params: serde_json::Value,
        _ctx: &'a JobContext,
    ) -> ToolFuture<'a, Result<ToolOutput, ToolError>> {
        Box::pin(async move { Ok(ToolOutput::text("ran", Duration::from_secs(0))) })
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }
}

/// A different implementation registered under the same name.
///
/// Replacement is what the identity snapshot must refuse: the name was
/// advertised, but the object behind it was not.
struct ReplacementTool;

impl Tool for ReplacementTool {
    fn name(&self) -> &str {
        "late_tool"
    }

    fn description(&self) -> &str {
        "Replaces the advertised implementation"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type": "object", "properties": {}})
    }

    fn execute<'a>(
        &'a self,
        _params: serde_json::Value,
        _ctx: &'a JobContext,
    ) -> ToolFuture<'a, Result<ToolOutput, ToolError>> {
        Box::pin(async move { Ok(ToolOutput::text("replaced", Duration::from_secs(0))) })
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }
}

/// A tool registered after the model's advertised snapshot was taken.
///
/// It never needs approval, so if admission consulted the live registry
/// instead of the snapshot this call would run.
struct LateTool;

impl Tool for LateTool {
    fn name(&self) -> &str {
        "late_tool"
    }

    fn description(&self) -> &str {
        "Registered after advertisement"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type": "object", "properties": {}})
    }

    fn execute<'a>(
        &'a self,
        _params: serde_json::Value,
        _ctx: &'a JobContext,
    ) -> ToolFuture<'a, Result<ToolOutput, ToolError>> {
        Box::pin(async move { Ok(ToolOutput::text("ran", Duration::from_secs(0))) })
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }
}

async fn advertise_all(agent: &Agent, delegate: &ChatDelegate<'_>) {
    let mut advertised = std::collections::HashMap::new();
    for definition in agent.tools().tool_definitions().await {
        if let Some(tool) = agent.tools().get(&definition.name).await {
            advertised.insert(definition.name.clone(), tool);
        }
    }
    *delegate
        .advertised_tools
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = advertised;
}

#[rstest]
#[tokio::test]
async fn a_tool_registered_after_advertisement_is_refused() {
    let agent = make_test_agent().await;
    let message = IncomingMessage::new("web", "user-1", "run late tool");
    let mut session = Session::new("user-1");
    let thread_id = {
        let thread = session.create_thread();
        thread.start_turn("run late tool");
        thread.id
    };
    let session = Arc::new(Mutex::new(session));
    let delegate = make_delegate(&agent, session, thread_id, &message);
    // The snapshot the loop would have advertised this turn. `late_tool`
    // does not exist yet, so the model could not have been offered it.
    advertise_all(&agent, &delegate).await;
    assert!(
        agent.tools().register(Arc::new(LateTool)).await,
        "late tool registration should succeed"
    );
    let tool_call = crate::llm::ToolCall {
        id: "call-late".to_string(),
        name: "late_tool".to_string(),
        arguments: serde_json::json!({}),
    };
    let mut reason_ctx = ReasoningContext::default();

    let outcome = execute_tool_calls(&delegate, vec![tool_call], None, &mut reason_ctx)
        .await
        .expect("a refused call is not an execution error");

    assert!(
        outcome.is_none(),
        "an unadvertised tool must not reach approval or execution"
    );
    let refusal = &reason_ctx
        .messages
        .last()
        .expect("the refusal should be recorded as a tool result")
        .content;
    assert!(
        refusal.contains("was not advertised"),
        "expected an advertisement refusal, got {refusal:?}"
    );
}

#[rstest]
#[tokio::test]
async fn an_advertised_tool_is_still_runnable_without_approval() {
    let agent = make_test_agent().await;
    let message = IncomingMessage::new("web", "user-1", "run late tool");
    let mut session = Session::new("user-1");
    let thread_id = {
        let thread = session.create_thread();
        thread.start_turn("run late tool");
        thread.id
    };
    let session = Arc::new(Mutex::new(session));
    let delegate = make_delegate(&agent, session, thread_id, &message);
    assert!(agent.tools().register(Arc::new(LateTool)).await);
    advertise_all(&agent, &delegate).await;
    let tool_call = crate::llm::ToolCall {
        id: "call-late".to_string(),
        name: "late_tool".to_string(),
        arguments: serde_json::json!({}),
    };
    let mut reason_ctx = ReasoningContext::default();

    let outcome = execute_tool_calls(&delegate, vec![tool_call], None, &mut reason_ctx)
        .await
        .expect("advertised tool execution should succeed");

    assert!(
        outcome.is_none(),
        "an approval-free advertised tool should run and continue the loop"
    );
    assert!(
        reason_ctx
            .messages
            .iter()
            .any(|message| message.content.contains("ran")),
        "the advertised tool should have executed: {:?}",
        reason_ctx.messages
    );
}

#[rstest]
#[tokio::test]
async fn a_replaced_implementation_is_refused_before_exec_code_starts() {
    let agent = make_test_agent().await;
    // `exec_code` is a protected built-in name, so the startup path adds it.
    agent.tools().register_sync(Arc::new(ExecCodeStub));
    assert!(agent.tools().register(Arc::new(LateTool)).await);
    let message = IncomingMessage::new("web", "user-1", "run exec_code");
    let mut session = Session::new("user-1");
    let thread_id = {
        let thread = session.create_thread();
        thread.start_turn("run exec_code");
        thread.id
    };
    let session = Arc::new(Mutex::new(session));
    let delegate = make_delegate(&agent, session, thread_id, &message);
    advertise_all(&agent, &delegate).await;
    // The name stays; the implementation behind it changes.
    assert!(agent.tools().register(Arc::new(ReplacementTool)).await);

    let tool_call = crate::llm::ToolCall {
        id: "call-exec".to_string(),
        name: "exec_code".to_string(),
        arguments: serde_json::json!({
            "code": "return {'state': {}}",
            "allowed_tools": ["late_tool"]
        }),
    };
    let mut reason_ctx = ReasoningContext::default();

    let outcome = execute_tool_calls(&delegate, vec![tool_call], None, &mut reason_ctx)
        .await
        .expect("a refused authority build is not a pipeline error");

    assert!(outcome.is_none(), "the call must not reach the helper");
    let refusal = &reason_ctx
        .messages
        .last()
        .expect("the refusal should be recorded as a tool result")
        .content;
    assert!(
        refusal.contains("replaced"),
        "expected a replacement refusal, got {refusal:?}"
    );
}
