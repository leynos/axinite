//! `exec_code` must run alone, never beside another tool in one batch.

use super::*;

/// A tool that records when it starts and finishes.
struct RecordingTool {
    name: &'static str,
    log: Arc<std::sync::Mutex<Vec<String>>>,
    hold: Duration,
}

impl Tool for RecordingTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        "records its execution window"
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
            self.log
                .lock()
                .expect("log")
                .push(format!("{}:start", self.name));
            tokio::time::sleep(self.hold).await;
            self.log
                .lock()
                .expect("log")
                .push(format!("{}:end", self.name));
            Ok(ToolOutput::text("ok", Duration::ZERO))
        })
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }
}

fn call(name: &str) -> crate::llm::ToolCall {
    crate::llm::ToolCall {
        id: format!("{name}-call"),
        name: name.to_string(),
        arguments: if name == "exec_code" {
            serde_json::json!({"code": "return {'state': {}}", "allowed_tools": []})
        } else {
            serde_json::json!({})
        },
    }
}

async fn run_calls(order: &[&str]) -> Vec<String> {
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let agent = make_test_agent().await;
    agent.tools().register_sync(Arc::new(RecordingTool {
        name: "exec_code",
        log: Arc::clone(&log),
        hold: Duration::from_millis(100),
    }));
    agent.tools().register_sync(Arc::new(RecordingTool {
        name: "other_tool",
        log: Arc::clone(&log),
        hold: Duration::from_millis(10),
    }));
    let message = IncomingMessage::new("web", "user-1", "run tools");
    let mut session = Session::new("user-1");
    let thread_id = {
        let thread = session.create_thread();
        thread.start_turn("run tools");
        thread.id
    };
    let session = Arc::new(Mutex::new(session));
    let delegate = make_delegate(&agent, session, thread_id, &message);
    advertise_all(&agent, &delegate).await;
    let mut reason_ctx = ReasoningContext::default();

    execute_tool_calls(
        &delegate,
        order.iter().map(|name| call(name)).collect(),
        None,
        &mut reason_ctx,
    )
    .await
    .expect("tool execution should succeed");

    log.lock().expect("log").clone()
}

#[tokio::test]
async fn exec_code_runs_before_a_later_tool_without_overlap() {
    let log = run_calls(&["exec_code", "other_tool"]).await;
    let position = |entry: &str| {
        log.iter()
            .position(|line| line == entry)
            .unwrap_or_else(|| panic!("missing {entry} in {log:?}"))
    };
    assert!(
        position("exec_code:end") < position("other_tool:start"),
        "the later tool must not start before exec_code finishes: {log:?}"
    );
}

#[tokio::test]
async fn a_tool_before_exec_code_finishes_before_it_starts() {
    let log = run_calls(&["other_tool", "exec_code"]).await;
    let position = |entry: &str| {
        log.iter()
            .position(|line| line == entry)
            .unwrap_or_else(|| panic!("missing {entry} in {log:?}"))
    };
    assert!(
        position("other_tool:end") < position("exec_code:start"),
        "exec_code must not start beside an earlier tool: {log:?}"
    );
}
