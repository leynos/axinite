//! Revocation checks on the execution paths.
//!
//! Inline and parallel dispatch must refuse an advertised implementation that
//! was removed or replaced after the model was offered it; running the
//! retained object would execute something the caller never approved.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A tool whose only observable effect is its execution counter.
struct CountingTool {
    name: &'static str,
    calls: Arc<AtomicUsize>,
}

impl Tool for CountingTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        "records whether it ran"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }

    fn execute<'a>(
        &'a self,
        _params: serde_json::Value,
        _ctx: &'a JobContext,
    ) -> ToolFuture<'a, Result<ToolOutput, ToolError>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(ToolOutput::text("ran", Duration::ZERO))
        })
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }
}

fn counting(name: &'static str, calls: &Arc<AtomicUsize>) -> Arc<dyn Tool> {
    Arc::new(CountingTool {
        name,
        calls: Arc::clone(calls),
    })
}

fn call(name: &str) -> crate::llm::ToolCall {
    crate::llm::ToolCall {
        id: format!("{name}-call"),
        name: name.to_string(),
        arguments: serde_json::json!({}),
    }
}

/// Run `calls` through the dispatcher after applying `revoke` to the registry.
async fn execute_after_revocation<F, Fut>(
    registered: Vec<Arc<dyn Tool>>,
    calls: Vec<crate::llm::ToolCall>,
    revoke: F,
) -> (
    ReasoningContext,
    Option<crate::agent::agentic_loop::LoopOutcome>,
)
where
    F: FnOnce(Arc<ToolRegistry>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let agent = make_test_agent().await;
    for tool in registered {
        agent.tools().register_sync(tool);
    }
    let message = IncomingMessage::new("web", "user-1", "run revoked tool");
    let mut session = Session::new("user-1");
    let thread_id = {
        let thread = session.create_thread();
        thread.start_turn("run revoked tool");
        thread.id
    };
    let session = Arc::new(Mutex::new(session));
    let delegate = make_delegate(&agent, session, thread_id, &message);
    advertise_all(&agent, &delegate).await;
    revoke(agent.tools().clone()).await;

    let mut reason_ctx = ReasoningContext::default();
    let outcome = execute_tool_calls(&delegate, calls, None, &mut reason_ctx)
        .await
        .expect("a refusal is recorded as a tool result, not a pipeline error");
    (reason_ctx, outcome)
}

fn refusals(reason_ctx: &ReasoningContext, phrase: &str) -> usize {
    reason_ctx
        .messages
        .iter()
        .filter(|message| message.content.contains(phrase))
        .count()
}

#[rstest]
#[tokio::test]
async fn a_removed_implementation_is_refused_inline() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (reason_ctx, outcome) = execute_after_revocation(
        vec![counting("pinned_tool", &calls)],
        vec![call("pinned_tool")],
        |registry| async move {
            registry.unregister("pinned_tool").await;
        },
    )
    .await;

    assert!(outcome.is_none(), "the call must not reach execution");
    assert_eq!(calls.load(Ordering::SeqCst), 0, "the removed tool ran");
    assert_eq!(
        refusals(&reason_ctx, "removed after it was advertised"),
        1,
        "{:?}",
        reason_ctx.messages
    );
}

#[rstest]
#[tokio::test]
async fn a_replaced_implementation_is_refused_inline() {
    let original = Arc::new(AtomicUsize::new(0));
    let replacement = Arc::new(AtomicUsize::new(0));
    let replacement_calls = Arc::clone(&replacement);
    let (reason_ctx, outcome) = execute_after_revocation(
        vec![counting("pinned_tool", &original)],
        vec![call("pinned_tool")],
        |registry| async move {
            registry.unregister("pinned_tool").await;
            registry.register_sync(counting("pinned_tool", &replacement_calls));
        },
    )
    .await;

    assert!(outcome.is_none(), "the call must not reach execution");
    assert_eq!(original.load(Ordering::SeqCst), 0, "the stale tool ran");
    assert_eq!(replacement.load(Ordering::SeqCst), 0, "the replacement ran");
    assert_eq!(
        refusals(&reason_ctx, "replaced after it was advertised"),
        1,
        "{:?}",
        reason_ctx.messages
    );
}

#[rstest]
#[tokio::test]
async fn removed_implementations_are_refused_in_parallel() {
    let first = Arc::new(AtomicUsize::new(0));
    let second = Arc::new(AtomicUsize::new(0));
    let (reason_ctx, outcome) = execute_after_revocation(
        vec![counting("pinned_a", &first), counting("pinned_b", &second)],
        vec![call("pinned_a"), call("pinned_b")],
        |registry| async move {
            registry.unregister("pinned_a").await;
            registry.unregister("pinned_b").await;
        },
    )
    .await;

    assert!(outcome.is_none(), "the batch must not reach execution");
    assert_eq!(first.load(Ordering::SeqCst), 0, "a removed tool ran");
    assert_eq!(second.load(Ordering::SeqCst), 0, "a removed tool ran");
    assert_eq!(
        refusals(&reason_ctx, "removed after it was advertised"),
        2,
        "{:?}",
        reason_ctx.messages
    );
}

#[rstest]
#[tokio::test]
async fn replaced_implementations_are_refused_in_parallel() {
    let original_a = Arc::new(AtomicUsize::new(0));
    let original_b = Arc::new(AtomicUsize::new(0));
    let replacement_a = Arc::new(AtomicUsize::new(0));
    let replacement_b = Arc::new(AtomicUsize::new(0));
    let replacement_a_calls = Arc::clone(&replacement_a);
    let replacement_b_calls = Arc::clone(&replacement_b);
    let (reason_ctx, outcome) = execute_after_revocation(
        vec![
            counting("pinned_a", &original_a),
            counting("pinned_b", &original_b),
        ],
        vec![call("pinned_a"), call("pinned_b")],
        |registry| async move {
            registry.unregister("pinned_a").await;
            registry.unregister("pinned_b").await;
            registry.register_sync(counting("pinned_a", &replacement_a_calls));
            registry.register_sync(counting("pinned_b", &replacement_b_calls));
        },
    )
    .await;

    assert!(outcome.is_none(), "the batch must not reach execution");
    for (label, counter) in [
        ("original a", &original_a),
        ("original b", &original_b),
        ("replacement a", &replacement_a),
        ("replacement b", &replacement_b),
    ] {
        assert_eq!(counter.load(Ordering::SeqCst), 0, "{label} ran");
    }
    assert_eq!(
        refusals(&reason_ctx, "replaced after it was advertised"),
        2,
        "{:?}",
        reason_ctx.messages
    );
}
