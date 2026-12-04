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

pub use request::{RunError, RunLimits, RunOutcome, RunRequest};

use self::converse::{Conversation, Settled, greet};

pub use self::program::{HELPER_ENV, HELPER_NAME, HelperProgram};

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

/// Admission and supervision for one-shot helper runs.
pub struct Supervisor {
    permits: Arc<Semaphore>,
    program: HelperProgram,
}

impl Supervisor {
    /// Creates a supervisor for the resolved helper.
    ///
    /// # Errors
    ///
    /// Returns [`RunError`] when no executable is available.
    pub fn resolve() -> Result<Self, RunError> {
        Ok(Self {
            permits: permits(),
            program: HelperProgram::resolve()?,
        })
    }

    /// Creates a supervisor for an explicit executable.
    ///
    /// # Parameters
    ///
    /// - `program`: the helper to launch; the path is not checked here, so a
    ///   missing executable fails at spawn.
    ///
    /// # Returns
    ///
    /// A supervisor sharing the process-wide admission pool.
    pub fn with_program(program: HelperProgram) -> Self {
        Self {
            permits: permits(),
            program,
        }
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
        let run = tokio::time::timeout_at(deadline, async {
            greet(&mut stdout).await?;
            write_encoded(&mut stdin, &start).await?;
            Session {
                stdin: &mut stdin,
                stdout: &mut stdout,
                request: conversation.request,
                broker: conversation.broker,
                job_ctx: conversation.job_ctx,
                deadline,
            }
            .drive()
            .await
        })
        .await;

        stderr_task.abort();
        let settled = Settled {
            run,
            guarded,
            stdin,
        };
        settled.finish(&request.run_id).await
    }
}

/// The pipes one run talks over, and the authority it talks with.
struct Session<'a, W, R> {
    stdin: &'a mut W,
    stdout: &'a mut R,
    request: &'a RunRequest,
    broker: &'a Arc<BrokerContext>,
    job_ctx: &'a JobContext,
    /// The absolute deadline the run was admitted with. Checked inside the
    /// broker before dispatch and before a resume is sent, because the outer
    /// timeout polls the run future before the timer.
    deadline: tokio::time::Instant,
}

/// The run-wide callback budgets the parent enforces itself.
///
/// The helper counts suspensions too, but the parent must not rely on a
/// process it is isolating from: a non-conforming helper could otherwise make
/// unbounded callbacks and unbounded bytes cross the boundary.
struct CallbackBudget {
    remaining_calls: u64,
    remaining_bytes: u64,
}

impl CallbackBudget {
    /// Take one callback and its encoded size out of the budget.
    fn charge(&mut self, call: &HostCall) -> Result<(), RunError> {
        if self.remaining_calls == 0 {
            return Err(RunError::RuntimeCrash(
                "run exceeded its callback budget".to_string(),
            ));
        }
        let size = encoded_size(call);
        self.charge_bytes(size)?;
        self.remaining_calls -= 1;
        Ok(())
    }

    /// Charge the value the parent returned for one callback.
    ///
    /// Both directions count: a helper that made many small calls could
    /// otherwise return far more than the budget intended, because the request
    /// side alone is bounded.
    fn charge_result(&mut self, value: &serde_json::Value) -> Result<(), RunError> {
        let size = encoded_size(value);
        self.charge_bytes(size)
    }

    /// Deduct `size` from the byte budget, refusing the run if it overflows.
    fn charge_bytes(&mut self, size: u64) -> Result<(), RunError> {
        if size > self.remaining_bytes {
            return Err(RunError::RuntimeCrash(
                "run exceeded its callback byte budget".to_string(),
            ));
        }
        self.remaining_bytes -= size;
        Ok(())
    }
}

/// The encoded size of a value, saturating so a serialization failure is
/// charged as the whole budget rather than silently free.
fn encoded_size<T: serde::Serialize>(value: &T) -> u64 {
    serde_json::to_vec(value)
        .map(|encoded| encoded.len() as u64)
        .unwrap_or(u64::MAX)
}

impl<W: AsyncWrite + Unpin, R: AsyncRead + Unpin> Session<'_, W, R> {
    /// Drive one run to its terminal message.
    ///
    /// A refusal sent back to the helper ends the run: continuing to read
    /// would let a non-conforming helper keep asking after its denial.
    async fn drive(&mut self) -> Result<RunOutcome, RunError> {
        let mut output = String::new();
        let mut next_call_id = 0_u64;
        let mut budget = CallbackBudget {
            remaining_calls: self.request.limits.max_suspensions,
            remaining_bytes: u64::try_from(MAX_FRAME_BYTES).unwrap_or(u64::MAX),
        };
        loop {
            match read_message(self.stdout).await? {
                HelperToParent::GuestOutput(chunk) => {
                    self.check_run(&chunk.run_id, "output for another run")?;
                    append_bounded(&mut output, &chunk.text, MAX_CAPTURED_OUTPUT_BYTES);
                }
                HelperToParent::HostCall(call) => {
                    // `next_call_id` starts at zero, so `call_id <=
                    // next_call_id` already rejects the reserved id zero as
                    // well as any repeat.
                    if call.call_id <= next_call_id {
                        return Err(RunError::RuntimeCrash(
                            "unexpected host callback".to_string(),
                        ));
                    }
                    self.check_run(&call.run_id, "callback for another run")?;
                    budget.charge(&call)?;
                    next_call_id = call.call_id;
                    if let Some(denial) = self.answer(call, &mut budget).await? {
                        return Err(denial);
                    }
                }
                HelperToParent::Terminal(terminal) => {
                    self.check_run(&terminal.run_id, "terminal for another run")?;
                    // The run future is polled before the outer timer, so a
                    // terminal that is ready on the same poll must still
                    // respect the deadline.
                    if tokio::time::Instant::now() >= self.deadline {
                        return Err(RunError::Timeout);
                    }
                    return terminal_outcome(terminal.outcome, output);
                }
                HelperToParent::Hello(_) => {
                    return Err(RunError::RuntimeCrash(
                        "duplicate helper greeting".to_string(),
                    ));
                }
            }
        }
    }

    /// Refuse a message that belongs to a different run.
    fn check_run(&self, run_id: &str, message: &str) -> Result<(), RunError> {
        if run_id == self.request.run_id {
            return Ok(());
        }
        Err(RunError::RuntimeCrash(message.to_string()))
    }

    /// Mediate one callback and send the parent's outcome back.
    ///
    /// A denial is terminal: the outcome is sent so the guest sees the typed
    /// refusal, and the run ends there rather than waiting for another
    /// message. `None` means the callback succeeded and the run continues.
    async fn answer(
        &mut self,
        call: HostCall,
        budget: &mut CallbackBudget,
    ) -> Result<Option<RunError>, RunError> {
        if tokio::time::Instant::now() >= self.deadline {
            return Err(RunError::Timeout);
        }
        let mediated = self
            .broker
            .mediate_until(
                CallRequest {
                    name: &call.name,
                    arguments: &call.arguments,
                },
                self.job_ctx,
                Some(self.deadline),
            )
            .await;
        // The broker refuses to dispatch once the deadline has passed. If the
        // clock ran out while it was working, the run times out even when the
        // effect happened just before the boundary: no resume is sent.
        if tokio::time::Instant::now() >= self.deadline {
            return Err(RunError::Timeout);
        }
        let (outcome, denial) = match mediated {
            Ok(value) => {
                budget.charge_result(&value).map_err(|_| {
                    RunError::PostDispatchFailure(
                        "the callback result exceeded the run's byte budget".to_string(),
                    )
                })?;
                (CallOutcome::Value { value }, None)
            }
            Err(denial) => {
                let reported = RunError::ToolDenied(denial.clone());
                (
                    CallOutcome::Terminate {
                        code: denial.code,
                        message: truncate(denial.message),
                    },
                    Some(reported),
                )
            }
        };
        if tokio::time::Instant::now() >= self.deadline {
            return Err(RunError::Timeout);
        }
        write_message(
            self.stdin,
            &ParentToHelper::ResumeRun(ResumeRun {
                run_id: self.request.run_id.clone(),
                call_id: call.call_id,
                outcome,
            }),
        )
        .await?;
        Ok(denial)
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
        TerminalOutcome::ToolError { code, message } => Err(RunError::ToolDenied(BrokerDenial {
            code,
            message: truncate(message),
        })),
        TerminalOutcome::ResourceLimitExceeded { message } => {
            Err(RunError::ResourceLimitExceeded(truncate(message)))
        }
        TerminalOutcome::RuntimeCrash { message } => Err(RunError::RuntimeCrash(truncate(message))),
    }
}
