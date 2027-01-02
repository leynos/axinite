//! The deadline and byte budgets are the parent's own guarantees.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use monty_protocol::{HelperToParent, HostCall, Terminal, TerminalOutcome, encode_frame};
use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

use super::*;

#[path = "tests/deadline.rs"]
mod deadline;
#[path = "tests/delivery.rs"]
mod delivery;
#[path = "tests/late_frame.rs"]
mod late_frame;
use crate::config::SafetyConfig;
use crate::safety::SafetyLayer;
use crate::tools::monty::broker::{BrokerServices, CallerPolicy};
use crate::tools::{ApprovalRequirement, NativeTool, ToolError, ToolOutput, ToolRegistry};

struct BigTool {
    calls: Arc<AtomicUsize>,
}

impl NativeTool for BigTool {
    fn name(&self) -> &str {
        "big"
    }

    fn description(&self) -> &str {
        "returns a result above the remaining byte budget"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }

    async fn execute(
        &self,
        _params: serde_json::Value,
        _ctx: &JobContext,
    ) -> Result<ToolOutput, ToolError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ToolOutput::success(
            serde_json::json!({"data": "x".repeat(200_000)}),
            Duration::ZERO,
        ))
    }

    fn requires_approval(&self, _params: &serde_json::Value) -> ApprovalRequirement {
        ApprovalRequirement::Never
    }
}

async fn broker(calls: &Arc<AtomicUsize>) -> Arc<BrokerContext> {
    let registry = ToolRegistry::new();
    registry.register_sync(Arc::new(BigTool {
        calls: Arc::clone(calls),
    }));
    let services = BrokerServices {
        tools: Arc::new(registry),
        safety: Arc::new(SafetyLayer::new(&SafetyConfig {
            max_output_length: 100_000,
            injection_check_enabled: false,
        })),
        hooks: None,
        policy: CallerPolicy {
            user_id: "test".to_string(),
            hook_context: "test".to_string(),
            auto_approved: Default::default(),
            permitted: Default::default(),
        },
    };
    Arc::new(
        BrokerContext::new(services, &["big".to_string()])
            .await
            .expect("broker"),
    )
}

fn request() -> RunRequest {
    RunRequest {
        run_id: "session".to_string(),
        code: String::new(),
        entrypoint: "main".to_string(),
        params: serde_json::json!({}),
        state: serde_json::json!({}),
        limits: RunLimits::default(),
    }
}

fn host_call(call_id: u64) -> HelperToParent {
    HelperToParent::HostCall(HostCall {
        run_id: "session".to_string(),
        call_id,
        name: "big".to_string(),
        arguments: serde_json::json!({}),
    })
}

async fn write<W: tokio::io::AsyncWrite + Unpin, T: serde::Serialize>(writer: &mut W, message: &T) {
    let frame = encode_frame(message).expect("encode");
    writer.write_all(&frame).await.expect("write frame");
}

/// Everything one driven session is built from.
struct SessionInputs<'a> {
    frames: &'a [HelperToParent],
    deadline: tokio::time::Instant,
    broker: &'a Arc<BrokerContext>,
    request: &'a RunRequest,
    job_ctx: &'a JobContext,
}

/// Drive one session over buffered duplex pipes, returning its resumes.
async fn drive(inputs: SessionInputs<'_>) -> (Result<RunOutcome, RunError>, Vec<u8>) {
    drive_with_dispatched(inputs, false).await
}

/// Drive a session that may already have dispatched a callback.
async fn drive_with_dispatched(
    inputs: SessionInputs<'_>,
    initially_dispatched: bool,
) -> (Result<RunOutcome, RunError>, Vec<u8>) {
    let SessionInputs {
        frames,
        deadline,
        broker,
        request,
        job_ctx,
    } = inputs;
    let (mut frame_writer, mut frame_reader) = duplex(1 << 20);
    let (mut control_writer, mut control_reader) = duplex(1 << 20);
    for frame in frames {
        write(&mut frame_writer, frame).await;
    }
    drop(frame_writer);
    let dispatched = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(initially_dispatched));
    let mut session = Session {
        stdin: &mut control_writer,
        stdout: &mut frame_reader,
        request,
        broker,
        job_ctx,
        dispatched: &dispatched,
        deadline,
    };
    let result = session.drive().await;
    drop(control_writer);
    let mut resumes = Vec::new();
    control_reader
        .read_to_end(&mut resumes)
        .await
        .expect("read resumes");
    (result, resumes)
}

fn resume_count(bytes: &[u8]) -> usize {
    let mut count = 0;
    let mut offset = 0;
    while offset + 4 <= bytes.len() {
        let length = u32::from_be_bytes(
            bytes[offset..offset + 4]
                .try_into()
                .expect("four-byte prefix"),
        ) as usize;
        offset += 4 + length;
        count += 1;
    }
    count
}

#[tokio::test]
async fn guest_output_is_capped_at_the_capture_limit() {
    let chunks: Vec<_> = (0..70)
        .map(|_| {
            HelperToParent::GuestOutput(monty_protocol::GuestOutput {
                run_id: "session".to_string(),
                stream: monty_protocol::GuestStream::Stdout,
                text: "x".repeat(1024),
            })
        })
        .collect();
    let mut frames = chunks;
    frames.push(HelperToParent::Terminal(Terminal {
        run_id: "session".to_string(),
        outcome: TerminalOutcome::Completed {
            result: serde_json::json!(null),
            state: serde_json::json!({}),
        },
    }));
    let broker = broker(&Arc::new(AtomicUsize::new(0))).await;
    let request = request();
    let (result, _) = drive(SessionInputs {
        frames: &frames,
        deadline: tokio::time::Instant::now() + Duration::from_secs(30),
        broker: &broker,
        request: &request,
        job_ctx: &JobContext::default(),
    })
    .await;

    let outcome = result.expect("the run completes");
    assert_eq!(outcome.output.len(), MAX_CAPTURED_OUTPUT_BYTES);
}

#[tokio::test]
async fn a_terminal_at_or_after_the_deadline_is_a_timeout() {
    let frames = [HelperToParent::Terminal(Terminal {
        run_id: "session".to_string(),
        outcome: TerminalOutcome::Completed {
            result: serde_json::json!(null),
            state: serde_json::json!({}),
        },
    })];
    let broker = broker(&Arc::new(AtomicUsize::new(0))).await;
    let request = request();
    let (result, resumes) = drive(SessionInputs {
        frames: &frames,
        deadline: tokio::time::Instant::now() - Duration::from_millis(1),
        broker: &broker,
        request: &request,
        job_ctx: &JobContext::default(),
    })
    .await;

    assert!(matches!(result, Err(RunError::Timeout)), "{result:?}");
    assert!(resumes.is_empty(), "no resume is sent after the deadline");
}

#[tokio::test]
async fn a_callback_at_or_after_the_deadline_is_a_timeout() {
    let frames = [host_call(1)];
    let calls = Arc::new(AtomicUsize::new(0));
    let broker = broker(&calls).await;
    let request = request();
    let (result, resumes) = drive(SessionInputs {
        frames: &frames,
        deadline: tokio::time::Instant::now() - Duration::from_millis(1),
        broker: &broker,
        request: &request,
        job_ctx: &JobContext::default(),
    })
    .await;

    assert!(matches!(result, Err(RunError::Timeout)), "{result:?}");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no tool runs after the deadline"
    );
    assert!(resumes.is_empty(), "no resume is sent after the deadline");
}

#[tokio::test]
async fn a_callback_result_beyond_the_budget_is_a_post_dispatch_failure() {
    let frames = [host_call(1), host_call(2), host_call(3)];
    let calls = Arc::new(AtomicUsize::new(0));
    let broker = broker(&calls).await;
    let request = request();
    let (result, resumes) = drive(SessionInputs {
        frames: &frames,
        deadline: tokio::time::Instant::now() + Duration::from_secs(30),
        broker: &broker,
        request: &request,
        job_ctx: &JobContext::default(),
    })
    .await;

    assert!(
        matches!(&result, Err(RunError::PostDispatchFailure(message))
            if message.contains("byte budget")),
        "{result:?}"
    );
    let effects = calls.load(Ordering::SeqCst);
    assert!(effects >= 2, "the effect happened before the budget failed");
    assert_eq!(
        resume_count(&resumes),
        effects - 1,
        "the failing callback's result is never resumed"
    );
}

#[test]
fn an_after_dispatch_denial_is_a_post_dispatch_failure() {
    let denial = BrokerDenial::new(
        monty_protocol::DenialCode::ContractError,
        "tool result exceeds the callback frame limit",
    )
    .after_dispatch();
    assert!(matches!(
        denial_error(&denial),
        RunError::PostDispatchFailure(message) if message.contains("frame limit")
    ));

    let early = BrokerDenial::new(
        monty_protocol::DenialCode::NotAllowed,
        "tool is not selected",
    );
    assert!(matches!(denial_error(&early), RunError::ToolDenied(_)));
    assert!(!early.after_dispatch);
}

#[test]
fn an_undelivered_post_dispatch_refusal_keeps_its_signal() {
    let post_dispatch =
        RunError::PostDispatchFailure("the result exceeded the frame limit".to_string());
    let error = undelivered(
        RunError::RuntimeCrash("cannot write to the helper".to_string()),
        Some(&post_dispatch),
        false,
    );
    assert!(matches!(
        error,
        RunError::PostDispatchFailure(message) if message.contains("exceeded the frame limit")
    ));

    let early = RunError::ToolDenied(BrokerDenial::new(
        monty_protocol::DenialCode::NotAllowed,
        "tool is not selected",
    ));
    assert!(matches!(
        undelivered(
            RunError::RuntimeCrash("cannot write to the helper".to_string()),
            Some(&early),
            false
        ),
        RunError::RuntimeCrash(_)
    ));

    // A successful callback is post-dispatch even with no denial to report.
    assert!(matches!(
        undelivered(
            RunError::RuntimeCrash("cannot write to the helper".to_string()),
            None,
            true
        ),
        RunError::PostDispatchFailure(message) if message.contains("could not be delivered")
    ));
    // A pre-dispatch failure with nothing to report stays a transport error.
    assert!(matches!(
        undelivered(
            RunError::RuntimeCrash("cannot write to the helper".to_string()),
            None,
            false
        ),
        RunError::RuntimeCrash(_)
    ));
}
