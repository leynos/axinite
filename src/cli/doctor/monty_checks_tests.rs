//! Every outcome is observable without depending on an installed helper.

use super::*;

#[tokio::test]
async fn an_unrunnable_helper_fails_the_check() {
    let result =
        check_monty_with_program(HelperProgram::at("/nonexistent/axinite-monty-helper")).await;
    assert!(
        matches!(result, CheckResult::Fail(message) if message.contains("failed")),
        "a helper that cannot start must fail the check"
    );
}

#[tokio::test]
async fn an_unresolvable_helper_is_skipped() {
    let result = check_monty_resolved(None).await;
    assert!(
        matches!(&result, CheckResult::Skip(message) if message.contains("not installed")),
        "an unresolvable helper must be skipped"
    );
}

/// A protocol-speaking stub stands in for the helper.
///
/// The three runs complete, echo the tool result, and deny the callback,
/// which is exactly what the probes require. The stub keeps stdin open so
/// the supervisor's `StartRun` write cannot race its exit.
#[cfg(unix)]
#[tokio::test]
async fn a_reachable_helper_passes_every_probe() {
    use monty_protocol::{DenialCode, HelperToParent, Terminal, TerminalOutcome};

    let directory = tempfile::tempdir().expect("temp dir");
    write_frames(
        &directory.path().join("first.frames"),
        &[
            monty_protocol::hello(),
            HelperToParent::Terminal(Terminal {
                run_id: "doctor".to_string(),
                outcome: TerminalOutcome::Completed {
                    result: serde_json::Value::Null,
                    state: serde_json::json!({}),
                },
            }),
        ],
    );
    write_frames(
        &directory.path().join("second.frames"),
        &[
            monty_protocol::hello(),
            HelperToParent::Terminal(Terminal {
                run_id: "doctor-round-trip".to_string(),
                outcome: TerminalOutcome::Completed {
                    result: serde_json::json!({"echoed": "doctor"}),
                    state: serde_json::json!({}),
                },
            }),
        ],
    );
    write_frames(
        &directory.path().join("third.frames"),
        &[
            monty_protocol::hello(),
            HelperToParent::Terminal(Terminal {
                run_id: "doctor-callback".to_string(),
                outcome: TerminalOutcome::ToolError {
                    code: DenialCode::ApprovalRequired,
                    message: "approval required".to_string(),
                },
            }),
        ],
    );
    let script = directory.path().join("stub-helper.sh");
    ambient_fs::write(
        &script,
        "#!/bin/sh\n\
         dir=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\n\
         n=$(cat \"$dir/count\" 2>/dev/null || echo 0)\n\
         n=$((n + 1))\n\
         printf '%s\\n' \"$n\" > \"$dir/count\"\n\
         if [ \"$n\" -le 1 ]; then cat \"$dir/first.frames\"; \
         elif [ \"$n\" -eq 2 ]; then cat \"$dir/second.frames\"; \
         else cat \"$dir/third.frames\"; fi\n\
         cat >/dev/null\n",
    )
    .expect("write stub");
    ambient_fs::set_permissions(&script, ambient_fs::Permissions::from_mode(0o755))
        .expect("make stub executable");

    let result = check_monty_with_program(HelperProgram::at(script)).await;
    assert!(
        matches!(result, CheckResult::Pass(_)),
        "a reachable helper must pass"
    );
}

#[cfg(unix)]
fn write_frames(path: &std::path::Path, messages: &[monty_protocol::HelperToParent]) {
    let mut bytes = Vec::new();
    for message in messages {
        bytes.extend(monty_protocol::encode_frame(message).expect("encode"));
    }
    ambient_fs::write(path, bytes).expect("write frames");
}
