//! End-to-end tests that drive the helper binary over its framed protocol.

use std::io::{BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use monty_protocol::{
    CallOutcome, DenialCode, GuestLimits, HelperToParent, ParentToHelper, ResumeRun, StartRun,
    TerminalOutcome, ToolDefinition, decode_frame, read_frame, write_frame,
};
use serde_json::{Value, json};

struct Helper {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Helper {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_axinite-monty-helper"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn the helper");
        let stdin = child.stdin.take().expect("helper stdin");
        let stdout = BufReader::new(child.stdout.take().expect("helper stdout"));
        let mut helper = Self {
            child,
            stdin,
            stdout,
        };
        assert!(matches!(helper.read(), HelperToParent::Hello(_)));
        helper
    }

    fn send(&mut self, message: &ParentToHelper) {
        write_frame(&mut self.stdin, message).expect("write a frame");
        self.stdin.flush().expect("flush stdin");
    }

    fn read(&mut self) -> HelperToParent {
        let payload = read_frame(&mut self.stdout).expect("read a frame");
        decode_frame(&payload).expect("decode a frame")
    }

    /// The next frame, or `None` when the helper ended without writing one.
    fn try_read(&mut self) -> Option<HelperToParent> {
        let payload = read_frame(&mut self.stdout).ok()?;
        decode_frame(&payload).ok()
    }

    fn start_run(&mut self, request: &StartRun) {
        self.send(&ParentToHelper::StartRun(request.clone()));
    }

    fn terminal(&mut self) -> TerminalOutcome {
        match self.read() {
            HelperToParent::Terminal(terminal) => terminal.outcome,
            other => panic!("expected a terminal message, got {other:?}"),
        }
    }

    fn answer(&mut self, call: monty_protocol::HostCall, value: Value) {
        self.send(&ParentToHelper::ResumeRun(ResumeRun {
            run_id: call.run_id,
            call_id: call.call_id,
            outcome: CallOutcome::Value { value },
        }));
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn limits() -> GuestLimits {
    GuestLimits {
        max_memory_bytes: 64 * 1024 * 1024,
        max_recursion_depth: 256,
        max_suspensions: 4096,
        max_feed_millis: 2_000,
        max_turn_millis: 2_000,
        max_output_bytes: 65_536,
    }
}

fn request(code: &str, tools: Vec<ToolDefinition>) -> StartRun {
    StartRun {
        run_id: "run_1".to_owned(),
        code: code.to_owned(),
        entrypoint: "main".to_owned(),
        params: json!({"count": 42}),
        state: json!({}),
        tools,
        limits: limits(),
    }
}

fn echo_tool() -> ToolDefinition {
    ToolDefinition {
        name: "echo".to_owned(),
        description: "Echo the supplied text.".to_owned(),
        parameters: json!({
            "type": "object",
            "properties": {"text": {"type": "string"}},
            "required": ["text"],
            "additionalProperties": false
        }),
    }
}

#[test]
fn completes_with_result_and_state() {
    let mut helper = Helper::start();
    helper.start_run(&request(
        "return {'result': params['count'] + 1, 'state': state}",
        Vec::new(),
    ));
    match helper.terminal() {
        TerminalOutcome::Completed { result, state } => {
            assert_eq!(result, json!(43));
            assert_eq!(state, json!({}));
        }
        other => panic!("expected completion, got {other:?}"),
    }
}

#[test]
fn mediates_a_tool_call() {
    let mut helper = Helper::start();
    helper.start_run(&request(
        "value = await echo(text='hi')\nreturn {'result': value, 'state': state}",
        vec![echo_tool()],
    ));
    match helper.read() {
        HelperToParent::HostCall(call) => {
            assert_eq!(call.name, "echo");
            assert_eq!(call.arguments, json!({"text": "hi"}));
            helper.answer(call, json!({"echoed": "hi"}));
        }
        other => panic!("expected a host call, got {other:?}"),
    }
    match helper.terminal() {
        TerminalOutcome::Completed { result, .. } => {
            assert_eq!(result, json!({"echoed": "hi"}));
        }
        other => panic!("expected completion, got {other:?}"),
    }
}

#[test]
fn reports_a_tool_termination() {
    let mut helper = Helper::start();
    helper.start_run(&request(
        "value = await echo(text='hi')\nreturn {'result': value, 'state': state}",
        vec![echo_tool()],
    ));
    let HelperToParent::HostCall(call) = helper.read() else {
        panic!("expected a host call");
    };
    helper.send(&ParentToHelper::ResumeRun(ResumeRun {
        run_id: call.run_id,
        call_id: call.call_id,
        outcome: CallOutcome::Terminate {
            code: DenialCode::ToolFailed,
            message: "upstream failed".to_owned(),
        },
    }));
    match helper.terminal() {
        TerminalOutcome::ToolError { code, message } => {
            assert_eq!(code, DenialCode::ToolFailed);
            assert_eq!(message, "upstream failed");
        }
        other => panic!("expected a tool error, got {other:?}"),
    }
}

#[test]
fn reports_a_script_error() {
    let mut helper = Helper::start();
    helper.start_run(&request("raise ValueError('boom')", Vec::new()));
    match helper.terminal() {
        TerminalOutcome::ScriptError { message } => {
            assert!(message.contains("ValueError"), "{message}");
            assert!(message.contains("boom"), "{message}");
        }
        other => panic!("expected a script error, got {other:?}"),
    }
}

/// Run `code` with no tools and require its terminal script error to mention
/// `fragment`. The guest refuses several operations before it can answer, and
/// every refusal must reach the parent as a script error naming the cause.
fn assert_script_error_mentions(code: &str, fragment: &str) {
    let mut helper = Helper::start();
    helper.start_run(&request(code, Vec::new()));
    match helper.terminal() {
        TerminalOutcome::ScriptError { message } => {
            assert!(message.contains(fragment), "{message}");
        }
        other => panic!("expected a script error, got {other:?}"),
    }
}

#[test]
fn requires_the_returned_state_object() {
    assert_script_error_mentions("return {'result': 1}", "state");
}

#[test]
fn denies_operating_system_access() {
    assert_script_error_mentions(
        "open('/etc/passwd')\nreturn {'result': None, 'state': state}",
        "operating-system",
    );
}

#[test]
fn denies_concurrent_tool_calls() {
    let mut helper = Helper::start();
    helper.start_run(&request(
        "import asyncio\nfirst, second = await asyncio.gather(echo(text='a'), echo(text='b'))\nreturn {'result': [first, second], 'state': state}",
        vec![echo_tool()],
    ));
    let HelperToParent::HostCall(call) = helper.read() else {
        panic!("expected a host call");
    };
    helper.answer(call, json!("a"));
    match helper.terminal() {
        TerminalOutcome::ScriptError { message } => {
            assert!(message.contains("concurrent tool calls"), "{message}");
        }
        other => panic!("expected a script error, got {other:?}"),
    }
}

#[test]
fn enforces_the_feed_time_limit() {
    let mut helper = Helper::start();
    let mut request = request("while True:\n    pass", Vec::new());
    request.limits.max_feed_millis = 100;
    request.limits.max_turn_millis = 100;
    helper.start_run(&request);
    match helper.terminal() {
        TerminalOutcome::ResourceLimitExceeded { message } => {
            assert!(message.contains("time limit"), "{message}");
        }
        other => panic!("expected a resource limit, got {other:?}"),
    }
}

#[test]
fn rejects_a_reserved_entrypoint() {
    let mut helper = Helper::start();
    let mut request = request("return {'state': state}", Vec::new());
    request.entrypoint = "state".to_owned();
    helper.start_run(&request);
    match helper.terminal() {
        TerminalOutcome::RuntimeCrash { message } => {
            assert!(message.contains("reserved"), "{message}");
        }
        other => panic!("expected a rejected request, got {other:?}"),
    }
}

/// A budget above the helper's own ceiling is refused before any guest runs.
///
/// The value passes the wire contract's 512 MiB limit, so the refusal comes
/// from `check_guest_memory` rather than the protocol validator.
#[test]
fn rejects_a_guest_budget_above_the_helper_ceiling() {
    let mut helper = Helper::start();
    let mut request = request("return {'state': state}", Vec::new());
    request.limits.max_memory_bytes = 320 * 1024 * 1024;
    helper.start_run(&request);
    match helper.terminal() {
        TerminalOutcome::RuntimeCrash { message } => {
            assert!(message.contains("exceeds the helper ceiling"), "{message}");
        }
        other => panic!("expected a rejected request, got {other:?}"),
    }
}

/// An allocation over the armed budget fails inside the child, not the parent.
///
/// The budget is far below Monty's tracker, so the tracker or the allocator's
/// hard ceiling may fire first; either way the helper must end the run with a
/// memory failure while the parent survives to read it.
#[test]
fn a_guest_over_its_armed_budget_fails_in_the_child() {
    let mut helper = Helper::start();
    let mut request = request(
        "text = 'x' * (8 * 1024 * 1024)\nreturn {'result': len(text), 'state': state}",
        Vec::new(),
    );
    request.limits.max_memory_bytes = 1024 * 1024;
    helper.start_run(&request);
    match helper.try_read() {
        Some(HelperToParent::Terminal(terminal)) => match terminal.outcome {
            TerminalOutcome::ResourceLimitExceeded { message }
            | TerminalOutcome::RuntimeCrash { message } => {
                let message = message.to_lowercase();
                assert!(
                    message.contains("memory")
                        || message.contains("resource")
                        || message.contains("allocation"),
                    "{message}"
                );
            }
            other => panic!("expected a memory failure, got {other:?}"),
        },
        Some(other) => panic!("expected a terminal frame, got {other:?}"),
        None => {
            let status = helper.child.wait().expect("wait for the helper");
            assert_eq!(
                status.code(),
                Some(monty_types::OOM_EXIT_CODE),
                "the helper ended without a memory failure: {status:?}"
            );
        }
    }
}
