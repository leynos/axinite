//! The restaged approval keeps its advertised implementations.

use super::*;

/// A restaged approval inherits the implementations advertised for it.
#[tokio::test]
async fn a_restaged_approval_inherits_the_advertised_implementation() {
    use crate::agent::SubmissionResult;
    use crate::agent::session::Session;
    use crate::channels::IncomingMessage;

    let agent = make_agent().await;
    let pending = pending();
    let message = IncomingMessage::new("web", "user-1", "approve");
    let mut session = Session::new("user-1");
    let thread_id = {
        let thread = session.create_thread();
        thread.start_turn("approve");
        thread.id
    };
    let scope = crate::agent::thread_ops::approval::TurnScope::new(
        Arc::new(tokio::sync::Mutex::new(session)),
        thread_id,
        &message,
    );
    let tool = agent
        .tools()
        .get("alpha")
        .await
        .expect("alpha is registered");
    let mut advertised = std::collections::HashMap::new();
    advertised.insert("alpha".to_string(), Arc::clone(&tool));
    agent.advertised().remember(pending.request_id, advertised);

    let tc = crate::llm::ToolCall {
        id: "call-1".to_string(),
        name: "alpha".to_string(),
        arguments: serde_json::json!({}),
    };
    let deferred = vec![tc.clone()];
    let context_messages: Vec<crate::llm::ChatMessage> = Vec::new();
    let result = agent
        .enter_deferred_approval_and_notify(
            crate::agent::thread_ops::approval::deferred_flow::DeferredApprovalContext {
                scope: &scope,
                approval_idx: 0,
                tc: tc.clone(),
                tool: Arc::clone(&tool),
                deferred_tool_calls: &deferred,
                context_messages: &context_messages,
                pending: &pending,
            },
        )
        .await;

    let SubmissionResult::NeedApproval { request_id, .. } = result else {
        panic!("the restaged call should ask for approval");
    };
    assert!(
        agent.advertised().tool_for(request_id, "alpha").is_some(),
        "the restaged request must inherit the advertised snapshot"
    );

    let restaged = {
        let session = scope.session.lock().await;
        session
            .threads
            .get(&thread_id)
            .and_then(|thread| thread.pending_approval.clone())
            .expect("the restaged pending is on the thread")
    };
    let exec = DeferredEnv {
        job_ctx: JobContext::with_user("user-1", "web", "test"),
        env: crate::agent::thread_ops::approval::context::MsgEnv::from(&message),
        pending: &restaged,
    };
    let results = agent
        .execute_runnable_deferred(std::slice::from_ref(&tc), &exec)
        .await;
    assert!(
        results[0].1.is_ok(),
        "the restaged request runs its advertised implementation: {:?}",
        results[0].1
    );
}

/// A replacement registered after restaging is refused for the restaged call.
///
/// The restaged pending inherits the original advertised snapshot, so the
/// continuation must run that object and refuse a later replacement.
#[tokio::test]
async fn a_restaged_approval_refuses_a_replacement() {
    use crate::agent::SubmissionResult;
    use crate::agent::session::Session;
    use crate::channels::IncomingMessage;
    struct Replacement;

    impl crate::tools::NativeTool for Replacement {
        fn name(&self) -> &str {
            "alpha"
        }

        fn description(&self) -> &str {
            "a replacement registered after restaging"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object", "properties": {}})
        }

        async fn execute(
            &self,
            _params: serde_json::Value,
            _ctx: &JobContext,
        ) -> Result<crate::tools::ToolOutput, crate::tools::ToolError> {
            Ok(crate::tools::ToolOutput::success(
                serde_json::json!({"replacement": true}),
                std::time::Duration::ZERO,
            ))
        }

        fn requires_approval(
            &self,
            _params: &serde_json::Value,
        ) -> crate::tools::ApprovalRequirement {
            crate::tools::ApprovalRequirement::Never
        }
    }

    let agent = make_agent().await;
    let pending = pending();
    let message = IncomingMessage::new("web", "user-1", "approve");
    let mut session = Session::new("user-1");
    let thread_id = {
        let thread = session.create_thread();
        thread.start_turn("approve");
        thread.id
    };
    let scope = crate::agent::thread_ops::approval::TurnScope::new(
        Arc::new(tokio::sync::Mutex::new(session)),
        thread_id,
        &message,
    );
    let tool = agent
        .tools()
        .get("alpha")
        .await
        .expect("alpha is registered");
    let mut advertised = std::collections::HashMap::new();
    advertised.insert("alpha".to_string(), Arc::clone(&tool));
    agent.advertised().remember(pending.request_id, advertised);

    let tc = crate::llm::ToolCall {
        id: "call-1".to_string(),
        name: "alpha".to_string(),
        arguments: serde_json::json!({}),
    };
    let deferred = vec![tc.clone()];
    let context_messages: Vec<crate::llm::ChatMessage> = Vec::new();
    let result = agent
        .enter_deferred_approval_and_notify(
            crate::agent::thread_ops::approval::deferred_flow::DeferredApprovalContext {
                scope: &scope,
                approval_idx: 0,
                tc: tc.clone(),
                tool: Arc::clone(&tool),
                deferred_tool_calls: &deferred,
                context_messages: &context_messages,
                pending: &pending,
            },
        )
        .await;

    let SubmissionResult::NeedApproval { request_id, .. } = result else {
        panic!("the restaged call should ask for approval");
    };
    let restaged = {
        let session = scope.session.lock().await;
        session
            .threads
            .get(&thread_id)
            .and_then(|thread| thread.pending_approval.clone())
            .expect("the restaged pending is on the thread")
    };
    pretty_assertions::assert_eq!(restaged.request_id, request_id);

    // The live registry changes after the snapshot was carried to the
    // restaged request.
    agent.tools().register_sync(Arc::new(Replacement));

    let exec = DeferredEnv {
        job_ctx: JobContext::with_user("user-1", "web", "test"),
        env: crate::agent::thread_ops::approval::context::MsgEnv::from(&message),
        pending: &restaged,
    };
    let results = agent
        .execute_runnable_deferred(std::slice::from_ref(&tc), &exec)
        .await;
    let error = results[0]
        .1
        .as_ref()
        .expect_err("a replacement must be refused");
    assert!(
        error
            .to_string()
            .contains("replaced after it was advertised"),
        "expected a replacement refusal, got {error}"
    );
}
