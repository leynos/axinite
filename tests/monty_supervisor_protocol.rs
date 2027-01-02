//! Protocol integrity and process lifecycle of the Monty supervisor.
//!
//! These tests forge frames with a fake helper, so they exercise the parent's
//! own checks rather than the interpreter. They are Linux-only because the
//! fake helper is a shell script and the lifecycle assertion reads `/proc`.

#![cfg(target_os = "linux")]

#[path = "support/monty.rs"]
mod support;

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Semaphore;

use axinite::tools::ToolError;
use axinite::tools::monty::runner::{
    HelperProgram, MAX_CONCURRENT_RUNS, RunError, RunLimits, RunRequest, Supervisor,
};
use serde_json::json;
use support::{context_with, require_helper, run, skip_without_helper, write_frames, write_script};

/// A fresh admission pool for one test, so parallel tests cannot contend.
fn pool() -> Arc<Semaphore> {
    Arc::new(Semaphore::new(MAX_CONCURRENT_RUNS))
}

fn request(run_id: &str) -> RunRequest {
    RunRequest {
        run_id: run_id.to_string(),
        code: "return {'state': {}}".to_string(),
        entrypoint: "main".to_string(),
        params: json!({}),
        state: json!({}),
        limits: RunLimits::default(),
    }
}

#[tokio::test]
async fn a_malformed_helper_fails_the_run() {
    let Some(_) = skip_without_helper() else {
        return;
    };
    let temp = tempfile::tempdir().expect("tempdir");
    let script = write_script(temp.path(), "malformed", "#!/bin/sh\nprintf 'nonsense'\n");
    let ctx = context_with(vec![], &[]).await;

    let error = run(&script, &ctx, "return {'state': {}}", &[])
        .await
        .expect_err("malformed");
    assert!(matches!(error, ToolError::ExecutionFailed(_)), "{error:?}");
}

#[tokio::test]
async fn a_callback_for_another_run_is_refused() {
    let temp = tempfile::tempdir().expect("tempdir");
    let frames = temp.path().join("frames.bin");
    write_frames(
        &frames,
        &[
            r#"{"kind":"hello","protocol_version":1}"#,
            r#"{"kind":"host_call","run_id":"other-run","call_id":1,"name":"ghost","arguments":{}}"#,
        ],
    );
    let script = write_script(
        temp.path(),
        "wrong-run",
        &format!("#!/bin/sh\ncat {}\nexec sleep 30\n", frames.display()),
    );

    let ctx = context_with(vec![], &[]).await;
    let broker = ctx.monty_broker().expect("broker");
    let error = Supervisor::with_pool(HelperProgram::at(&script), pool())
        .run(request("fixed-run"), &broker, &ctx)
        .await
        .expect_err("foreign callback");

    assert!(
        matches!(&error, RunError::RuntimeCrash(message) if message.contains("callback for another run")),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_replayed_callback_id_is_refused() {
    let temp = tempfile::tempdir().expect("tempdir");
    let frames = temp.path().join("frames.bin");
    write_frames(
        &frames,
        &[
            r#"{"kind":"hello","protocol_version":1}"#,
            r#"{"kind":"host_call","run_id":"fixed-run","call_id":1,"name":"echo","arguments":{}}"#,
            r#"{"kind":"host_call","run_id":"fixed-run","call_id":1,"name":"echo","arguments":{}}"#,
        ],
    );
    let script = write_script(
        temp.path(),
        "replayed",
        &format!("#!/bin/sh\ncat {}\nexec sleep 30\n", frames.display()),
    );

    // The tool must succeed on its first call, or the denial would end the run
    // before the replayed id could be read; a replay is what this test refuses.
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let tool = support::stub(
        "echo",
        &calls,
        axinite::tools::ApprovalRequirement::Never,
        json!({"ok": true}),
    );
    let ctx = context_with(vec![tool], &["echo"]).await;
    let broker = ctx.monty_broker().expect("broker");
    let error = Supervisor::with_pool(HelperProgram::at(&script), pool())
        .run(request("fixed-run"), &broker, &ctx)
        .await
        .expect_err("replayed callback id");

    assert!(
        matches!(&error, RunError::RuntimeCrash(message) if message.contains("unexpected host callback")),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_terminal_for_another_run_is_refused() {
    let temp = tempfile::tempdir().expect("tempdir");
    let frames = temp.path().join("frames.bin");
    write_frames(
        &frames,
        &[
            r#"{"kind":"hello","protocol_version":1}"#,
            r#"{"kind":"terminal","run_id":"other-run","outcome":{"status":"completed","result":null,"state":{}}}"#,
        ],
    );
    let script = write_script(
        temp.path(),
        "wrong-terminal",
        &format!("#!/bin/sh\ncat {}\nexec sleep 30\n", frames.display()),
    );

    let ctx = context_with(vec![], &[]).await;
    let broker = ctx.monty_broker().expect("broker");
    let error = Supervisor::with_pool(HelperProgram::at(&script), pool())
        .run(request("fixed-run"), &broker, &ctx)
        .await
        .expect_err("foreign terminal");

    assert!(
        matches!(&error, RunError::RuntimeCrash(message) if message.contains("terminal for another run")),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_dropped_run_future_leaves_no_helper_process() {
    let Some(_) = skip_without_helper() else {
        return;
    };
    let temp = tempfile::tempdir().expect("tempdir");
    let frames = temp.path().join("frames.bin");
    let pidfile = temp.path().join("helper.pid");
    write_frames(&frames, &[r#"{"kind":"hello","protocol_version":1}"#]);
    let script = write_script(
        temp.path(),
        "slow",
        &format!(
            "#!/bin/sh\necho $$ > {}\ncat {}\nexec sleep 60\n",
            pidfile.display(),
            frames.display()
        ),
    );

    let ctx = context_with(vec![], &[]).await;

    // Start the run, then wait for the fake helper to record its pid. Elapsed
    // time is not evidence that it started: a delayed spawn would make the
    // cancellation race a missing pidfile instead of a live process.
    let running =
        tokio::spawn(async move { run(&script, &ctx, "return {'state': {}}", &[]).await });
    let startup_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !pidfile.exists() {
        assert!(
            tokio::time::Instant::now() < startup_deadline,
            "the fake helper did not start"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    running.abort();
    let _ = running.await;

    let pid = std::fs::read_to_string(&pidfile)
        .expect("the fake helper records its pid")
        .trim()
        .to_string();
    let proc_entry = format!("/proc/{pid}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while std::path::Path::new(&proc_entry).exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "helper process {pid} survived cancellation"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// A helper that dies after the handshake must not poison the parent.
///
/// The crashed run has to fail, release its admission slot and leave the
/// supervisor able to start a healthy helper from the same pool. This is the
/// crash-then-success witness the plan asks for.
#[tokio::test]
async fn a_crashed_helper_is_followed_by_a_successful_run() {
    let Some(helper) = skip_without_helper() else {
        return;
    };
    let temp = tempfile::tempdir().expect("tempdir");
    let frames = temp.path().join("hello.bin");
    write_frames(&frames, &[r#"{"kind":"hello","protocol_version":1}"#]);
    // Greets, then exits without answering the start request.
    let crashing = write_script(
        temp.path(),
        "crasher",
        &format!("#!/bin/sh\ncat {}\nexit 9\n", frames.display()),
    );
    let ctx = context_with(vec![], &[]).await;
    let broker = ctx.monty_broker().expect("broker");
    // One permit: the healthy run can only start if the crashed run released
    // its slot.
    let shared_pool = Arc::new(Semaphore::new(1));

    let crashed = Supervisor::with_pool(HelperProgram::at(&crashing), Arc::clone(&shared_pool))
        .run(request("crashed-run"), &broker, &ctx)
        .await;
    assert!(
        crashed.is_err(),
        "a helper that exits mid-run must fail the run, got {crashed:?}"
    );

    let healthy = Supervisor::with_pool(HelperProgram::at(&helper), Arc::clone(&shared_pool))
        .run(request("healthy-run"), &broker, &ctx)
        .await;
    assert!(
        healthy.is_ok(),
        "the next run should succeed from the release of the crashed run's slot: {healthy:?}"
    );
}

/// A completion whose `state` is not an object is refused.
///
/// The real helper validates the guest's state, but the parent must not rely
/// on a process it is isolating from to honour the parent's contract.
#[tokio::test]
async fn a_completion_with_non_object_state_is_refused() {
    let temp = tempfile::tempdir().expect("tempdir");
    let frames = temp.path().join("frames.bin");
    write_frames(
        &frames,
        &[
            r#"{"kind":"hello","protocol_version":1}"#,
            r#"{"kind":"terminal","run_id":"fixed-run","outcome":{"status":"completed","result":null,"state":[]}}"#,
        ],
    );
    let script = write_script(
        temp.path(),
        "bad-state",
        &format!("#!/bin/sh\ncat {}\nexec sleep 30\n", frames.display()),
    );
    let ctx = context_with(vec![], &[]).await;
    let broker = ctx.monty_broker().expect("broker");

    let error = Supervisor::with_pool(HelperProgram::at(&script), pool())
        .run(request("fixed-run"), &broker, &ctx)
        .await
        .expect_err("non-object state");

    assert!(
        matches!(&error, RunError::RuntimeCrash(message) if message.contains("non-object state")),
        "{error:?}"
    );
}

/// A start request too large for one frame is refused before spawning.
#[tokio::test]
async fn an_oversized_request_is_refused_before_spawning() {
    let ctx = context_with(vec![], &[]).await;
    let broker = ctx.monty_broker().expect("broker");
    let mut oversized = request("huge-run");
    oversized.code = "x".repeat(300 * 1024);

    // Nothing exists at this path, so reaching the spawn step would report
    // `Spawn`; the encoded-frame refusal must come first.
    let error = Supervisor::with_pool(
        HelperProgram::at("/nonexistent/axinite-monty-helper"),
        pool(),
    )
    .run(oversized, &broker, &ctx)
    .await
    .expect_err("oversized request");

    assert!(matches!(error, RunError::RequestTooLarge), "{error:?}");
}

/// A deadline no instant can represent fails before anything is spawned.
#[tokio::test]
async fn an_unrepresentable_deadline_is_refused_before_spawning() {
    let ctx = context_with(vec![], &[]).await;
    let broker = ctx.monty_broker().expect("broker");
    let mut unrepresentable = request("huge-deadline");
    unrepresentable.limits.deadline = std::time::Duration::MAX;

    let error = Supervisor::with_pool(
        HelperProgram::at("/nonexistent/axinite-monty-helper"),
        pool(),
    )
    .run(unrepresentable, &broker, &ctx)
    .await
    .expect_err("unrepresentable deadline");

    assert!(matches!(error, RunError::InvalidLimit), "{error:?}");
}

#[tokio::test]
async fn a_helper_with_another_protocol_version_is_refused() {
    let temp = tempfile::tempdir().expect("tempdir");
    let frames = temp.path().join("hello.bin");
    write_frames(&frames, &[r#"{"kind":"hello","protocol_version":2}"#]);
    let script = write_script(
        temp.path(),
        "wrong-version",
        &format!("#!/bin/sh\ncat {}\nexec sleep 30\n", frames.display()),
    );

    let ctx = context_with(vec![], &[]).await;
    let broker = ctx.monty_broker().expect("broker");
    let error = Supervisor::with_pool(HelperProgram::at(&script), pool())
        .run(request("fixed-run"), &broker, &ctx)
        .await
        .expect_err("version mismatch");

    assert!(
        matches!(&error, RunError::RuntimeCrash(message)
            if message.contains("unexpected helper greeting")),
        "{error:?}"
    );
}

#[path = "monty_supervisor_protocol/lifecycle.rs"]
mod lifecycle;
#[path = "monty_supervisor_protocol/timeout.rs"]
mod timeout;
