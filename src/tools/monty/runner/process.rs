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
            Ok(status) => {
                log_exit(status);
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

/// Record how the helper process ended.
///
/// A zero exit or a signal is the ordinary path: the supervisor kills a
/// finished helper. Any other exit code is the helper reporting a fatal
/// condition before it could send a terminal frame.
fn log_exit(status: std::process::ExitStatus) {
    let exit_code = status.code().unwrap_or(-1);
    let success = status.success();
    if success || status.code().is_none() {
        tracing::debug!(
            operation = "monty.reap",
            exit_code,
            success,
            "Monty helper exited"
        );
    } else {
        tracing::warn!(
            operation = "monty.reap",
            exit_code,
            success,
            "Monty helper exited with an error"
        );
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
        let permit = RetainedPermit(self._permit.take());
        // `Drop` cannot await, so the reap moves to a detached task on the
        // current runtime. That task outlives this future's cancellation.
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            tracing::error!("no runtime to reap the helper; retaining its admission slot");
            return;
        };
        // Register before spawning so shutdown cannot observe an empty count
        // while this reaper is about to start. The registration clears when
        // this task ends, whether the wait completed or the task was dropped.
        let registration = crate::tools::child_reaping::ReaperRegistration::started();
        handle.spawn(async move {
            let observed = match child.wait().await {
                Ok(_) => true,
                Err(error) if exit_was_observed(&error) => true,
                Err(error) => {
                    tracing::error!(%error, "helper exit was never observed; retaining its admission slot");
                    false
                }
            };
            if observed {
                permit.release();
            }
            registration.finish(observed);
        });
    }
}

/// An admission permit that is retained unless the exit was observed.
///
/// The runtime drops a detached task when it shuts down, before its wait can
/// complete. Dropping this holder then intentionally leaks the permit, so
/// shutdown cannot release a slot for a process whose exit was never seen.
struct RetainedPermit(Option<tokio::sync::OwnedSemaphorePermit>);

impl RetainedPermit {
    /// Release the slot; the child's exit has been observed.
    fn release(mut self) {
        drop(self.0.take());
    }
}

impl Drop for RetainedPermit {
    fn drop(&mut self) {
        if let Some(permit) = self.0.take() {
            std::mem::forget(permit);
        }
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
        .map_err(|error| {
            // The error kind is a bounded category; the executable path is
            // not recorded here because it can carry deployment layout data.
            tracing::warn!(
                operation = "monty.spawn",
                error_kind = ?error.kind(),
                "cannot start the Monty helper"
            );
            RunError::Spawn(error)
        })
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
///
/// The helper's stderr is not a trusted data channel: a panic payload or a
/// dependency's message can contain guest-derived text, and every
/// guest-visible diagnostic already travels over the wire protocol. Logging
/// an excerpt would put that text into the host's logs unsanitised, so only
/// the byte count is recorded. The stream must still be drained: leaving the
/// pipe unread would block a chatty helper.
pub(super) async fn drain_stderr<R: AsyncRead + Unpin>(mut stderr: R) {
    let mut discarded = 0usize;
    let mut buffer = [0_u8; 1024];
    while let Ok(read) = stderr.read(&mut buffer).await {
        if read == 0 {
            break;
        }
        discarded = discarded.saturating_add(read);
    }
    if discarded > 0 {
        tracing::debug!(
            operation = "monty.stderr",
            stderr_bytes = discarded,
            "Monty helper diagnostics discarded"
        );
    }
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
mod tests;
