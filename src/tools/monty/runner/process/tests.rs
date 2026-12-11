//! Child-guard lifecycle tests.
//!
//! Both paths must leave no process behind, and neither may return the
//! admission slot before the child has exited. `/proc` is the observable
//! the kill actually happened against.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rstest::fixture;
use tokio::sync::Semaphore;

use super::*;

fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

async fn released(semaphore: &Semaphore) -> bool {
    for _ in 0..500 {
        if semaphore.try_acquire().is_ok() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

/// A guard holding a live stand-in process, its pid, and its pool.
struct Pooled {
    guard: ChildGuard,
    pid: u32,
    semaphore: Arc<Semaphore>,
}

/// One fresh stand-in process and a one-slot admission pool.
///
/// Fallible so a spawn failure reports itself rather than panicking
/// inside setup, and so every lifecycle test starts from its own pool.
#[fixture]
fn pooled() -> Result<Pooled, std::io::Error> {
    let semaphore = Arc::new(Semaphore::new(1));
    let permit = Arc::clone(&semaphore)
        .try_acquire_owned()
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    let child = Command::new("sleep").arg("30").kill_on_drop(true).spawn()?;
    let pid = child
        .id()
        .ok_or_else(|| std::io::Error::other("a spawned child has a pid"))?;
    Ok(Pooled {
        guard: ChildGuard::new(child, permit),
        pid,
        semaphore,
    })
}

#[rstest::rstest]
#[tokio::test]
async fn reap_waits_for_exit_before_returning_admission(
    pooled: Result<Pooled, std::io::Error>,
) -> Result<(), Box<dyn std::error::Error>> {
    let Pooled {
        guard,
        pid,
        semaphore,
    } = pooled?;
    assert!(alive(pid), "the stand-in helper should be running");

    guard.reap().await?;

    assert!(!alive(pid), "reap must observe the process exit");
    assert!(
        semaphore.try_acquire().is_ok(),
        "admission is released once the child is reaped"
    );
    Ok(())
}

#[rstest::rstest]
#[tokio::test]
async fn a_dropped_guard_reaps_before_releasing_admission(
    pooled: Result<Pooled, std::io::Error>,
) -> Result<(), Box<dyn std::error::Error>> {
    let Pooled {
        guard,
        pid,
        semaphore,
    } = pooled?;

    drop(guard);

    assert!(
        released(&semaphore).await,
        "the detached reap should eventually return the permit"
    );
    assert!(
        !alive(pid),
        "the permit must not return while the helper is still exiting"
    );
    Ok(())
}

/// Only `ECHILD` proves the exit was observed some other way.
///
/// Every other wait error leaves the process state unknown, which is what
/// makes the guard retain the admission slot instead of releasing it.
#[test]
fn only_echild_counts_as_an_observed_exit() {
    assert!(exit_was_observed(&std::io::Error::from_raw_os_error(
        libc::ECHILD
    )));
    assert!(!exit_was_observed(&std::io::Error::other("wait failed")));
}

/// Helper diagnostics are drained, but their contents never reach the log.
///
/// The helper's stderr is untrusted: a panic payload or a dependency's
/// message can contain guest-derived text, so only the byte count is logged.
#[tokio::test]
#[tracing_test::traced_test]
async fn helper_stderr_contents_never_reach_the_log() {
    const SENTINEL: &str = "SENTINEL-TOKEN-7f3c9a1e";
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("printf '{SENTINEL}' >&2"))
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn the stderr writer");
    let stderr = child.stderr.take().expect("stderr is piped");

    drain_stderr(stderr).await;
    let _ = child.wait().await;

    assert!(
        !logs_contain(SENTINEL),
        "helper stderr contents must not be logged"
    );
    assert!(
        logs_contain("stderr_bytes"),
        "the drain should still be observable"
    );
}

/// Shutting the runtime down must not leave the helper running.
///
/// A detached reap cannot complete once the runtime that owned it is gone, so
/// the child is killed but may stay a zombie until this process exits. The
/// admission slot is retained rather than released for an exit no one
/// observed.
#[test]
fn runtime_shutdown_kills_the_helper_and_retains_admission() {
    let semaphore = Arc::new(Semaphore::new(1));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("build a runtime");
    let pid = runtime.block_on(async {
        let permit = Arc::clone(&semaphore)
            .try_acquire_owned()
            .expect("the fresh pool has a permit");
        let child = Command::new("sleep")
            .arg("30")
            .kill_on_drop(true)
            .spawn()
            .expect("spawn the stand-in helper");
        let pid = child.id().expect("a spawned child has a pid");
        let guard = ChildGuard::new(child, permit);
        tokio::spawn(async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        });
        tokio::task::yield_now().await;
        pid
    });

    drop(runtime);

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        // A zombie has finished executing; only its exit status is pending.
        let state = ambient_fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| stat.split_whitespace().nth(2).map(str::to_owned));
        match state.as_deref() {
            None | Some("Z") => break,
            Some(_) if std::time::Instant::now() >= deadline => {
                panic!("helper {pid} is still running after runtime shutdown")
            }
            Some(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    assert!(
        semaphore.try_acquire().is_err(),
        "an unobserved exit must retain the admission slot"
    );
}

/// A dropped guard is reaped while the runtime keeps running.
///
/// This is the graceful path: the detached reaper gets to run, so the child is
/// waited for and the admission slot is released before the runtime ends.
#[test]
fn a_dropped_guard_is_reaped_while_the_runtime_runs() {
    let semaphore = Arc::new(Semaphore::new(1));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("build a runtime");
    let pid = Arc::new(std::sync::Mutex::new(None));
    let recorded = Arc::clone(&pid);
    let pool = Arc::clone(&semaphore);
    runtime.block_on(async move {
        let permit = Arc::clone(&pool)
            .try_acquire_owned()
            .expect("the fresh pool has a permit");
        let child = Command::new("sleep")
            .arg("30")
            .kill_on_drop(true)
            .spawn()
            .expect("spawn the stand-in helper");
        *recorded.lock().expect("pid slot") = child.id();
        drop(ChildGuard::new(child, permit));
        for _ in 0..500 {
            if !alive(pid_of(&recorded)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    let pid = pid_of(&pid);
    assert!(!alive(pid), "the reaper must reap the helper");
    assert!(
        runtime.block_on(released(&semaphore)),
        "an observed exit releases the admission slot"
    );
    drop(runtime);
}

fn pid_of(slot: &Arc<std::sync::Mutex<Option<u32>>>) -> u32 {
    slot.lock().expect("pid slot").expect("a pid was recorded")
}
