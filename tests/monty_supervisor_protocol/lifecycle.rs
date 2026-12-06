//! Process lifecycle of the Monty supervisor against the real helper.

use super::*;

/// Poll `condition` until it holds or `limit` passes.
async fn wait_for(limit: Duration, mut condition: impl FnMut() -> bool) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        if condition() {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("condition not met before the deadline".to_string());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Whether a process entry still exists in `/proc`.
fn process_exists(pid: u32) -> bool {
    std::fs::metadata(format!("/proc/{pid}")).is_ok()
}

/// The live child processes of this test process running `helper`.
fn helper_children(helper: &std::path::Path) -> Vec<u32> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return found;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(exe) = std::fs::read_link(entry.path().join("exe")) else {
            continue;
        };
        if std::fs::canonicalize(exe).is_ok_and(|exe| exe == helper) {
            found.push(pid);
        }
    }
    found
}

/// Cancelling a run reaps the helper while the parent keeps running.
///
/// The application cancels job tasks during graceful shutdown while the
/// runtime stays alive; aborting the run future is that cancellation. The
/// exact helper PIDs observed before the abort must disappear from `/proc`
/// before the admission slot returns, so no helper process outlives the
/// cancellation in the parent's process tree.
#[tokio::test]
async fn a_cancelled_run_reaps_the_helper_while_the_parent_runs() {
    let Some(helper) = skip_without_helper() else {
        return;
    };
    let helper = std::fs::canonicalize(helper).expect("canonical helper path");
    let ctx = context_with(vec![], &[]).await;
    let broker = ctx.monty_broker().expect("broker");
    let permits = Arc::new(Semaphore::new(1));
    let supervisor = Supervisor::with_pool(HelperProgram::at(&helper), Arc::clone(&permits));
    let running = tokio::spawn({
        let ctx = ctx.clone();
        let broker = Arc::clone(&broker);
        async move {
            supervisor
                .run(
                    RunRequest {
                        code: "while True:\n    pass".to_string(),
                        ..request("cancelled")
                    },
                    &broker,
                    &ctx,
                )
                .await
        }
    });

    let mut children = Vec::new();
    wait_for(Duration::from_secs(10), || {
        children = helper_children(&helper);
        !children.is_empty()
    })
    .await
    .expect("the helper never started");

    running.abort();
    let _ = running.await;

    wait_for(Duration::from_secs(10), || {
        helper_children(&helper).is_empty() && children.iter().all(|pid| !process_exists(*pid))
    })
    .await
    .expect("the cancelled helper was not reaped");
    wait_for(Duration::from_secs(5), || permits.available_permits() == 1)
        .await
        .expect("the reaped helper did not return its admission slot");
}
