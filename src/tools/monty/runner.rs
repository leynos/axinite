//! Supervises one helper process per run.
//!
//! The supervisor owns admission, the process, its pipes and the run deadline.
//! Every exit path either sees the helper terminate or kills and reaps it
//! before returning, and a dropped future kills the child rather than orphaning
//! it. Side effects already performed by a tool callback are never replayed.

use std::sync::{Arc, OnceLock};

use monty_protocol::{
    CallOutcome, HelperToParent, HostCall, MAX_FRAME_BYTES, ParentToHelper, ResumeRun,
    TerminalOutcome, encode_frame,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use self::bounds::{append_bounded, truncate};
use self::process::{
    ChildGuard, Pipes, drain_stderr, read_message, spawn, write_encoded, write_message,
};
use crate::context::JobContext;
use crate::tools::monty::broker::{BrokerContext, BrokerDenial, CallRequest};

mod bounds;
mod converse;
mod process;
mod program;
mod request;
mod session;

pub use request::{RunError, RunLimits, RunOutcome, RunRequest};

use self::converse::{Conversation, Settled, greet};
use self::session::Session;

pub use self::program::{HELPER_ENV, HELPER_NAME, HelperProgram, HelperUnavailable};

/// Concurrent helper processes admitted across the whole process.
pub const MAX_CONCURRENT_RUNS: usize = 4;

/// Bytes of guest output retained before further output is discarded.
pub const MAX_CAPTURED_OUTPUT_BYTES: usize = 64 * 1024;

/// The largest result or state value the helper may return.
const MAX_TERMINAL_BYTES: usize = MAX_FRAME_BYTES;

/// The process-wide admission pool.
fn permits() -> Arc<Semaphore> {
    static PERMITS: OnceLock<Arc<Semaphore>> = OnceLock::new();
    Arc::clone(PERMITS.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_RUNS))))
}

/// Receives one finished run's outcome.
///
/// `Supervisor::run` holds no observability code of its own: the composition
/// root attaches the observer it wants, and tests attach none.
pub trait RunObserver: Send + Sync {
    /// Record one finished run.
    fn finished(
        &self,
        run_id: &str,
        elapsed: std::time::Duration,
        result: &Result<RunOutcome, RunError>,
    );
}

/// Admission and supervision for one-shot helper runs.
pub struct Supervisor {
    permits: Arc<Semaphore>,
    program: HelperProgram,
    observer: Option<Arc<dyn RunObserver>>,
}

impl Supervisor {
    /// The process-wide admission pool.
    ///
    /// Composition roots pass this explicitly. Tests and embedded callers
    /// supply their own pool through [`Supervisor::with_pool`], so a suite
    /// never contends with the process-wide pool by accident.
    pub fn global_permits() -> Arc<Semaphore> {
        permits()
    }

    /// Creates a supervisor for an explicit executable and admission pool.
    ///
    /// # Parameters
    ///
    /// - `program`: the helper to launch; the path is not checked here, so a
    ///   missing executable fails at spawn.
    /// - `permits`: the admission pool this supervisor draws from.
    pub fn with_pool(program: HelperProgram, permits: Arc<Semaphore>) -> Self {
        Self {
            permits,
            program,
            observer: None,
        }
    }

    /// Attaches the observer that records this supervisor's runs.
    pub fn with_observer(mut self, observer: Arc<dyn RunObserver>) -> Self {
        self.observer = Some(observer);
        self
    }

    /// Runs one request, admitting it or failing fast when saturated.
    ///
    /// # Parameters
    ///
    /// - `request`: the guest source, inputs and limits.
    /// - `broker`: the callback authority for this run; every guest callback
    ///   is answered through it.
    /// - `job_ctx`: the caller and job the run belongs to.
    ///
    /// # Returns
    ///
    /// The guest's result and state once the helper reports completion.
    ///
    /// # Errors
    ///
    /// Returns [`RunError`] for admission, spawn, protocol, timeout, script
    /// and callback failures. The deadline is measured from admission.
    pub async fn run(
        &self,
        request: RunRequest,
        broker: &Arc<BrokerContext>,
        job_ctx: &JobContext,
    ) -> Result<RunOutcome, RunError> {
        let started = std::time::Instant::now();
        let run_id = request.run_id.clone();
        let result = self.run_inner(request, broker, job_ctx).await;
        if let Some(observer) = &self.observer {
            observer.finished(&run_id, started.elapsed(), &result);
        }
        result
    }

    /// The supervision body, wrapped so every outcome is recorded once.
    async fn run_inner(
        &self,
        request: RunRequest,
        broker: &Arc<BrokerContext>,
        job_ctx: &JobContext,
    ) -> Result<RunOutcome, RunError> {
        let permit = self
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| RunError::Overloaded)?;
        // The budget is wall-clock from admission, so it is measured before
        // anything else this run does, including spawn and the handshake. A
        // direct caller can supply a duration no instant can represent.
        let deadline = tokio::time::Instant::now()
            .checked_add(request.limits.deadline)
            .ok_or(RunError::InvalidLimit)?;
        // The permit moves into the guard, so it is released by the same
        // cleanup that reaps the child — including when this future is
        // cancelled. `run_admitted` therefore cannot release it early.
        self.run_admitted(
            Conversation {
                request: &request,
                broker,
                job_ctx,
            },
            permit,
            deadline,
        )
        .await
    }

    async fn run_admitted(
        &self,
        conversation: Conversation<'_>,
        permit: OwnedSemaphorePermit,
        deadline: tokio::time::Instant,
    ) -> Result<RunOutcome, RunError> {
        let request = conversation.request;
        let guest_limits = request.limits.guest();
        // Encode the start request before anything is spawned: a request that
        // cannot fit the frame ceiling is invalid input, not a helper crash.
        let start = encode_frame(&ParentToHelper::StartRun(conversation.start(guest_limits)))
            .map_err(|_| RunError::RequestTooLarge)?;
        let spawned = spawn(&self.program).await?;
        // The guard reaps the child if this future is dropped mid-run, so the
        // permit above is never released while a helper is still exiting.
        let mut guarded = ChildGuard::new(spawned, permit);
        let Pipes {
            mut stdin,
            mut stdout,
            stderr,
        } = guarded.take_pipes()?;
        let stderr_task = tokio::spawn(drain_stderr(stderr));
        let dispatched = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let run = tokio::time::timeout_at(deadline, async {
            greet(&mut stdout).await?;
            write_encoded(&mut stdin, &start).await?;
            Session {
                stdin: &mut stdin,
                stdout: &mut stdout,
                request: conversation.request,
                broker: conversation.broker,
                job_ctx: conversation.job_ctx,
                dispatched: &dispatched,
                deadline,
            }
            .drive()
            .await
        })
        .await;
        // The outer timeout cancels the session future; the shared flag tells
        // whether a callback may already have run.
        let may_have_dispatched = dispatched.load(std::sync::atomic::Ordering::SeqCst);

        stderr_task.abort();
        let settled = Settled {
            run,
            guarded,
            stdin,
            may_have_dispatched,
        };
        settled.finish(&request.run_id).await
    }
}

fn terminal_outcome(outcome: TerminalOutcome, output: String) -> Result<RunOutcome, RunError> {
    match outcome {
        TerminalOutcome::Completed { result, state } => {
            // The real helper validates this, but the parent must not depend
            // on a helper it is isolating from to honour its own contract.
            if !state.is_object() {
                return Err(RunError::RuntimeCrash(
                    "helper returned a non-object state".to_string(),
                ));
            }
            if serde_json::to_vec(&result).map_or(true, |bytes| bytes.len() > MAX_TERMINAL_BYTES)
                || serde_json::to_vec(&state).map_or(true, |bytes| bytes.len() > MAX_TERMINAL_BYTES)
            {
                return Err(RunError::RuntimeCrash(
                    "helper returned an oversized result".to_string(),
                ));
            }
            Ok(RunOutcome {
                result,
                state,
                output,
            })
        }
        TerminalOutcome::ScriptError { message } => Err(RunError::ScriptError(truncate(message))),
        TerminalOutcome::ToolError { code, message } => Err(RunError::ToolDenied(
            BrokerDenial::new(code, truncate(message)),
        )),
        TerminalOutcome::ResourceLimitExceeded { message } => {
            Err(RunError::ResourceLimitExceeded(truncate(message)))
        }
        TerminalOutcome::RuntimeCrash { message } => Err(RunError::RuntimeCrash(truncate(message))),
    }
}
