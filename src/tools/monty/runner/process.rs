//! Child-process plumbing for the supervisor.
//!
//! Everything that touches the helper's pipes or process handle lives here, so
//! the supervision logic in [`super`] can be read as a state machine over
//! frames rather than a mix of protocol and process handling.

use std::process::Stdio;
use std::time::Duration;

use monty_protocol::{
    CancelRun, HelperToParent, MAX_FRAME_BYTES, ParentToHelper, decode_frame, encode_frame,
    validate_json_text,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

use super::{HelperProgram, RunError};

/// A spawned child that is killed and reaped even if the run future is dropped.
///
/// `kill_on_drop` only asks the runtime to terminate the process; it does not
/// wait for it. A cancelled run would then return, and a caller that released
/// an admission permit on return would free the slot while the helper was
/// still exiting. Dropping this guard moves the child and its permit into a
/// task spawned on the current Tokio runtime, which kills the child and waits
/// for it. The slot is released only after that wait succeeds, or when the
/// wait reports `ECHILD` (something else reaped it). If the wait fails for
/// any other reason, or no runtime is available to spawn the task, the
/// permit is retained rather than released for a process whose exit was not
/// observed. A runtime that has already shut down therefore holds the slot
/// for the rest of the process lifetime, which is the fail-closed choice.
pub(super) struct ChildGuard {
    child: Option<Child>,
    /// Held until the child has been reaped, so admission is not released
    /// while a helper is still exiting.
    _permit: Option<tokio::sync::OwnedSemaphorePermit>,
}

/// The three pipes one run talks over.
pub(super) struct Pipes<W, R> {
    /// Frames to the helper.
    pub(super) stdin: W,
    /// Frames from the helper.
    pub(super) stdout: R,
    /// Diagnostics, drained and discarded.
    pub(super) stderr: ChildStderr,
}

impl ChildGuard {
    /// Take ownership of a spawned child, ready for cancellation-safe cleanup.
    pub(super) fn new(child: Child, permit: tokio::sync::OwnedSemaphorePermit) -> Self {
        Self {
            child: Some(child),
            _permit: Some(permit),
        }
    }

    /// Take the child's pipes, or report which one was not piped.
    pub(super) fn take_pipes(&mut self) -> Result<Pipes<ChildStdin, ChildStdout>, RunError> {
        let child = self.child.as_mut().ok_or_else(|| {
            RunError::RuntimeCrash("the helper was reaped before its pipes were taken".to_string())
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| RunError::RuntimeCrash("helper stdin was not piped".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| RunError::RuntimeCrash("helper stdout was not piped".to_string()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| RunError::RuntimeCrash("helper stderr was not piped".to_string()))?;
        Ok(Pipes {
            stdin,
            stdout,
            stderr,
        })
    }

    /// Borrow the child, or `None` once the guard has been reaped.
    ///
    /// Returning `Option` keeps the accessor total: the supervisor calls it
    /// only before `reap`, and a disarmed guard simply yields nothing rather
    /// than panicking.
    pub(super) fn child(&mut self) -> Option<&mut Child> {
        self.child.as_mut()
    }

    /// Kill and reap the child here, rather than leaving it to `Drop`.
    ///
    /// The supervisor calls this on every finished run so the normal path
    /// reaps inline; `Drop` covers only the cancelled or panicked path.
    ///
    /// The child stays in the guard for the whole wait, so cancelling this
    /// future mid-wait leaves `Drop` a child to hand to its detached reap and
    /// the permit is still held. A wait error is reported to the caller and
    /// the guard is left armed, so `Drop` retries rather than releasing
    /// admission for a process whose exit was not observed.
    pub(super) async fn reap(mut self) -> Result<(), RunError> {
        let Some(child) = self.child.as_mut() else {
            return Ok(());
        };
        let _ = child.start_kill();
        match child.wait().await {
            Ok(_) => {
                self.child = None;
                Ok(())
            }
            Err(error) if exit_was_observed(&error) => {
                self.child = None;
                Ok(())
            }
            Err(error) => {
                tracing::error!(%error, "helper reap failed; admission stays held until cleanup");
                Err(RunError::RuntimeCrash(format!(
                    "helper cleanup could not be observed: {error}"
                )))
            }
        }
    }
}

/// Whether a failed wait nevertheless means the child has exited.
///
/// `ECHILD` reports that no unwaited child remains, so something else reaped
/// it and the process is gone. Any other error leaves its state unknown, and
/// admission must not be released on it.
fn exit_was_observed(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(libc::ECHILD)
    }
    #[cfg(not(unix))]
    {
        let _ = error;
        false
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = child.start_kill();
        // The permit moves into the same task that waits for the child, so
        // the admission slot is reclaimed only once the helper has actually
        // exited — including when this future was cancelled.
        let permit = self._permit.take();
        // `Drop` cannot await, so the reap moves to a detached task on the
        // current runtime. That task outlives this future's cancellation.
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            tracing::error!("no runtime to reap the helper; retaining its admission slot");
            if let Some(permit) = permit {
                std::mem::forget(permit);
            }
            return;
        };
        handle.spawn(async move {
            match child.wait().await {
                Ok(_) => drop(permit),
                Err(error) if exit_was_observed(&error) => drop(permit),
                Err(error) => {
                    tracing::error!(%error, "helper exit was never observed; retaining its admission slot");
                    if let Some(permit) = permit {
                        std::mem::forget(permit);
                    }
                }
            }
        });
    }
}

/// Starts a helper with cleared environment and piped standard streams.
pub(super) async fn spawn(program: &HelperProgram) -> Result<Child, RunError> {
    Command::new(program.path())
        .kill_on_drop(true)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("RUST_BACKTRACE", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(RunError::Spawn)
}

/// Gives the cancel write this long before the child is killed outright.
///
/// A helper that is not reading its stdin fills the pipe, and an unbounded
/// write would then outlast the deadline the caller asked for. Kill and reap
/// take precedence over a polite cancellation notice.
const CANCEL_GRACE: Duration = Duration::from_millis(100);

/// Asks the helper to cancel, then kills and reaps it.
///
/// The reap is unconditional: this returns only once the child has exited, so
/// a caller that releases an admission permit afterwards is releasing it for a
/// process that is actually gone.
pub(super) async fn terminate<W: AsyncWrite + Unpin>(
    child: Option<&mut Child>,
    run_id: &str,
    stdin: &mut W,
) {
    let cancel = CancelRun {
        run_id: run_id.to_string(),
    };
    let _ = tokio::time::timeout(
        CANCEL_GRACE,
        write_message(stdin, &ParentToHelper::CancelRun(cancel)),
    )
    .await;
    let _ = tokio::time::timeout(CANCEL_GRACE, stdin.shutdown()).await;
    if let Some(child) = child {
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}

/// Gives a finished helper one second to exit, then kills and reaps it.
pub(super) async fn finish_child(child: Option<&mut Child>) {
    let Some(child) = child else {
        return;
    };
    if tokio::time::timeout(Duration::from_secs(1), child.wait())
        .await
        .is_err()
    {
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}

/// Drains helper diagnostics without retaining or logging their contents.
pub(super) async fn drain_stderr<R: AsyncRead + Unpin>(mut stderr: R) {
    let mut buffer = [0_u8; 1024];
    while matches!(stderr.read(&mut buffer).await, Ok(read) if read > 0) {}
}

/// Reads one bounded, validated frame from the helper.
pub(super) async fn read_message<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<HelperToParent, RunError> {
    let mut prefix = [0_u8; 4];
    reader
        .read_exact(&mut prefix)
        .await
        .map_err(|_| RunError::RuntimeCrash("helper closed the protocol stream".to_string()))?;
    let length = u32::from_be_bytes(prefix) as usize;
    if length == 0 || length > MAX_FRAME_BYTES {
        return Err(RunError::RuntimeCrash("invalid frame length".to_string()));
    }
    let mut payload = vec![0_u8; length];
    reader
        .read_exact(&mut payload)
        .await
        .map_err(|_| RunError::RuntimeCrash("truncated helper frame".to_string()))?;
    let text = std::str::from_utf8(&payload)
        .map_err(|_| RunError::RuntimeCrash("helper frame is not UTF-8".to_string()))?;
    validate_json_text(text)
        .map_err(|_| RunError::RuntimeCrash("helper frame exceeds JSON limits".to_string()))?;
    decode_frame(&payload)
        .map_err(|_| RunError::RuntimeCrash("helper frame is not a valid message".to_string()))
}

/// Writes one already-encoded frame to the helper.
pub(super) async fn write_encoded<W: AsyncWrite + Unpin>(
    writer: &mut W,
    framed: &[u8],
) -> Result<(), RunError> {
    writer
        .write_all(framed)
        .await
        .map_err(|_| RunError::RuntimeCrash("cannot write to the helper".to_string()))
}

/// Writes one frame to the helper.
pub(super) async fn write_message<W: AsyncWrite + Unpin, T: serde::Serialize>(
    writer: &mut W,
    message: &T,
) -> Result<(), RunError> {
    let framed = encode_frame(message)
        .map_err(|_| RunError::RuntimeCrash("message exceeds the frame limit".to_string()))?;
    writer
        .write_all(&framed)
        .await
        .map_err(|_| RunError::RuntimeCrash("cannot write to the helper".to_string()))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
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
}
