//! The supervisor's outer timeout preserves a post-dispatch warning.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use axinite::context::JobContext;
use axinite::tools::{ApprovalRequirement, NativeTool, Tool, ToolOutput};

/// A tool that outlives the run deadline while it executes.
struct SlowTool {
    started: Arc<AtomicUsize>,
}

impl NativeTool for SlowTool {
    fn name(&self) -> &str {
        "slow"
    }

    fn description(&self) -> &str {
        "sleeps past the run deadline"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type": "object", "properties": {}})
    }

    async fn execute(
        &self,
        _params: serde_json::Value,
        _ctx: &JobContext,
    ) -> Result<ToolOutput, ToolError> {
        self.started.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(5)).await;
        Ok(ToolOutput::text("late", Duration::ZERO))
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }
}

/// Cancelling an in-flight callback by the outer timeout warns about the effect.
#[tokio::test]
async fn an_outer_timeout_cancelling_a_callback_keeps_the_warning() {
    let temp = tempfile::tempdir().expect("tempdir");
    let frames = temp.path().join("frames.bin");
    write_frames(
        &frames,
        &[
            r#"{"kind":"hello","protocol_version":1}"#,
            r#"{"kind":"host_call","run_id":"fixed-run","call_id":1,"name":"slow","arguments":{}}"#,
        ],
    );
    let script = write_script(
        temp.path(),
        "slow-callback",
        &format!("#!/bin/sh\ncat {}\nexec sleep 30\n", frames.display()),
    );

    let started = Arc::new(AtomicUsize::new(0));
    let tool: Arc<dyn Tool> = Arc::new(SlowTool {
        started: Arc::clone(&started),
    });
    let ctx = context_with(vec![tool], &["slow"]).await;
    let broker = ctx.monty_broker().expect("broker");
    let mut request = request("fixed-run");
    request.limits.deadline = Duration::from_millis(200);

    let error = Supervisor::with_pool(HelperProgram::at(&script), pool())
        .run(request, &broker, &ctx)
        .await
        .expect_err("the outer timeout cancels the callback");

    assert!(
        matches!(&error, RunError::PostDispatchFailure(message)
            if message.contains("timed out after a tool callback")),
        "{error:?}"
    );
    assert_eq!(
        started.load(Ordering::SeqCst),
        1,
        "the slow tool must have started before the timeout"
    );
}
