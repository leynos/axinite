//! One run's protocol session: its budget, frames and callback answers.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

/// Warning carried when a run times out after a callback may have run.
pub(super) const TIMEOUT_AFTER_DISPATCH: &str =
    "the run timed out after a tool callback was dispatched";

/// The pipes one run talks over, and the authority it talks with.
pub(super) struct Session<'a, W, R> {
    pub(super) stdin: &'a mut W,
    pub(super) stdout: &'a mut R,
    pub(super) request: &'a RunRequest,
    pub(super) broker: &'a Arc<BrokerContext>,
    pub(super) job_ctx: &'a JobContext,
    /// Whether any callback has been dispatched for this run.
    ///
    /// Shared with the supervisor so an outer timeout, which cancels this
    /// future, can still warn that a tool effect may have occurred.
    pub(super) dispatched: &'a Arc<AtomicBool>,
    /// The absolute deadline the run was admitted with. Checked inside the
    /// broker before dispatch and before a resume is sent, because the outer
    /// timeout polls the run future before the timer.
    pub(super) deadline: tokio::time::Instant,
}

/// The error to report when a message could not be delivered.
///
/// A post-dispatch failure must survive a broken control pipe: the tool's
/// effect already happened, so reporting only the transport error would lose
/// the fact that retrying is unsafe. A successful callback is post-dispatch
/// for the same reason even though it carries no denial.
fn undelivered(error: RunError, reported: Option<&RunError>, dispatched: bool) -> RunError {
    match reported {
        Some(RunError::PostDispatchFailure(message)) => RunError::PostDispatchFailure(format!(
            "{message}; the refusal could not be delivered: {error}"
        )),
        _ if dispatched => RunError::PostDispatchFailure(format!(
            "the callback ran but its result could not be delivered: {error}"
        )),
        _ => error,
    }
}

/// Why a broker denial ends the run.
///
/// A denial raised after the tool ran is a delivery failure, not a refusal:
/// the effect may already have happened, so the run must not be retried as if
/// nothing occurred.
fn denial_error(denial: &BrokerDenial) -> RunError {
    if denial.after_dispatch {
        RunError::PostDispatchFailure(format!("{}: {}", denial.code.as_str(), denial.message))
    } else {
        RunError::ToolDenied(denial.clone())
    }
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
    pub(super) async fn drive(&mut self) -> Result<RunOutcome, RunError> {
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
                        return Err(self.timeout_error());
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
            return Err(self.timeout_error());
        }
        // Mark the window before mediation: an outer timeout can cancel this
        // future mid-call, and the tool may already have run.
        let was_dispatched = self.dispatched.swap(true, Ordering::SeqCst);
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
        // A refusal raised before dispatch means no effect occurred, so the
        // run is not post-dispatch if nothing ran earlier.
        if let Err(denial) = &mediated
            && !denial.after_dispatch
        {
            self.dispatched.store(was_dispatched, Ordering::SeqCst);
        }
        // The broker refuses to dispatch once the deadline has passed. If the
        // clock ran out while it was working, the run times out even when the
        // effect happened just before the boundary: no resume is sent.
        if tokio::time::Instant::now() >= self.deadline {
            return Err(self.timeout_error());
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
                let reported = denial_error(&denial);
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
            return Err(self.timeout_error());
        }
        if let Err(error) = write_message(
            self.stdin,
            &ParentToHelper::ResumeRun(ResumeRun {
                run_id: self.request.run_id.clone(),
                call_id: call.call_id,
                outcome,
            }),
        )
        .await
        {
            return Err(undelivered(error, denial.as_ref(), denial.is_none()));
        }
        Ok(denial)
    }

    /// The timeout error, preserving the warning when an effect may have run.
    fn timeout_error(&self) -> RunError {
        if self.dispatched.load(Ordering::SeqCst) {
            RunError::PostDispatchFailure(TIMEOUT_AFTER_DISPATCH.to_string())
        } else {
            RunError::Timeout
        }
    }
}
#[cfg(test)]
#[path = "session/tests.rs"]
mod tests;
