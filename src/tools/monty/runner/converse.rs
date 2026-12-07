//! One run's caller-side values, greeting and close-out.
//!
//! `run_admitted` drives these, so the supervisor's own file stays a state
//! machine over the helper's frames rather than a mix of protocol, process and
//! message construction.

use std::sync::Arc;

use monty_protocol::{GuestLimits, HelperToParent, PROTOCOL_VERSION, StartRun};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

use super::process::{ChildGuard, finish_child, read_message, terminate};
use crate::context::JobContext;

use super::{BrokerContext, RunError, RunOutcome, RunRequest};

/// The caller-side values one run's conversation carries.
pub(super) struct Conversation<'a> {
    pub(super) request: &'a RunRequest,
    pub(super) broker: &'a Arc<BrokerContext>,
    pub(super) job_ctx: &'a JobContext,
}

impl Conversation<'_> {
    /// The start message this run sends.
    pub(super) fn start(&self, limits: GuestLimits) -> StartRun {
        StartRun {
            run_id: self.request.run_id.clone(),
            code: self.request.code.clone(),
            entrypoint: self.request.entrypoint.clone(),
            params: self.request.params.clone(),
            state: self.request.state.clone(),
            tools: self.broker.table().definitions(),
            limits,
        }
    }
}

/// Refuse a helper that does not greet with this protocol's version.
pub(super) async fn greet<R: AsyncRead + Unpin>(stdout: &mut R) -> Result<(), RunError> {
    match read_message(stdout).await? {
        HelperToParent::Hello(hello) if hello.protocol_version == PROTOCOL_VERSION => Ok(()),
        _ => Err(RunError::RuntimeCrash(
            "unexpected helper greeting".to_string(),
        )),
    }
}

/// Everything one run owns once its conversation has finished.
pub(super) struct Settled<W> {
    pub(super) run: Result<Result<RunOutcome, RunError>, tokio::time::error::Elapsed>,
    pub(super) guarded: ChildGuard,
    pub(super) stdin: W,
    /// Whether a callback may have run before the outer timeout fired.
    pub(super) may_have_dispatched: bool,
}

impl<W: AsyncWrite + Unpin> Settled<W> {
    /// Close the run out, reaping the child on every path.
    pub(super) async fn finish(self, run_id: &str) -> Result<RunOutcome, RunError> {
        let Settled {
            run,
            guarded,
            mut stdin,
            may_have_dispatched,
        } = self;
        match run {
            Ok(Ok(outcome)) => finish_completed(guarded, &mut stdin, outcome).await,
            Ok(Err(error)) => {
                cleanup_after_failure(guarded, &mut stdin, run_id, "a failed run").await;
                Err(error)
            }
            Err(_) => {
                cleanup_after_failure(guarded, &mut stdin, run_id, "a timeout").await;
                Err(timeout_error(may_have_dispatched))
            }
        }
    }
}

/// The error for an outer timeout, keeping the warning when an effect may
/// already have run.
fn timeout_error(may_have_dispatched: bool) -> RunError {
    if may_have_dispatched {
        RunError::PostDispatchFailure(super::session::TIMEOUT_AFTER_DISPATCH.to_string())
    } else {
        RunError::Timeout
    }
}

/// Shut the helper down and reap it after a completed run.
async fn finish_completed<W: AsyncWrite + Unpin>(
    mut guarded: ChildGuard,
    stdin: &mut W,
    outcome: RunOutcome,
) -> Result<RunOutcome, RunError> {
    let _ = stdin.shutdown().await;
    finish_child(guarded.child()).await;
    // A run that produced a result still has to prove its helper is gone
    // before admission is returned.
    guarded.reap().await?;
    Ok(outcome)
}

/// Terminate and reap a run that did not finish, logging cleanup failures.
async fn cleanup_after_failure<W: AsyncWrite + Unpin>(
    mut guarded: ChildGuard,
    stdin: &mut W,
    run_id: &str,
    context: &str,
) {
    terminate(guarded.child(), run_id, stdin).await;
    if let Err(cleanup) = guarded.reap().await {
        tracing::error!(%cleanup, "cleanup after {context} also failed");
    }
}
