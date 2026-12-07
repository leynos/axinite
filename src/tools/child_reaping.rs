//! Process-wide barrier for children whose reaping outlives the run future.
//!
//! A cancelled run cannot await the child's exit in `Drop`, so the guard hands
//! the wait to a detached reaper. Shutdown must not report completion while a
//! helper may still be exiting, nor claim success for an exit nobody observed:
//! the reaper registers here before it starts, reports whether the exit was
//! observed, and a waiter blocks until every registered reaper has finished or
//! its task was dropped.

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::Notify;

/// The counters one barrier tracks.
struct BarrierState {
    live: AtomicUsize,
    unobserved: AtomicUsize,
    reaped: Notify,
}

impl BarrierState {
    fn new() -> Self {
        Self {
            live: AtomicUsize::new(0),
            unobserved: AtomicUsize::new(0),
            reaped: Notify::const_new(),
        }
    }
}

/// Reaper tracking for one process, or for one test.
pub(crate) struct ReapBarrier {
    state: Arc<BarrierState>,
}

impl ReapBarrier {
    /// A barrier with no registrations.
    fn new() -> Self {
        Self {
            state: Arc::new(BarrierState::new()),
        }
    }

    /// Register a reaper before its task is spawned.
    fn start(&self) -> ReaperRegistration {
        self.state.live.fetch_add(1, Ordering::SeqCst);
        ReaperRegistration {
            state: Arc::clone(&self.state),
            observed: false,
        }
    }

    /// Wait, taking the unobserved baseline now (tests and local callers).
    #[cfg(test)]
    async fn wait(&self) -> ReapOutcome {
        self.wait_since(self.unobserved()).await
    }

    /// The unobserved-exit count at this instant.
    fn unobserved(&self) -> usize {
        self.state.unobserved.load(Ordering::SeqCst)
    }

    /// Wait until no detached reaper remains registered.
    ///
    /// Callers must first drop or await every task that can create a reaper;
    /// otherwise a reaper may register after the count was observed as zero.
    /// The outcome covers only reapers that finished after `unobserved_before`,
    /// which a caller takes before it starts cancelling work, so a failure in
    /// the cancellation window is not mistaken for a clean shutdown.
    async fn wait_since(&self, unobserved_before: usize) -> ReapOutcome {
        loop {
            let notified = self.state.reaped.notified();
            tokio::pin!(notified);
            // Register before the load so a finish between the two is not lost.
            notified.as_mut().enable();
            if self.state.live.load(Ordering::SeqCst) == 0 {
                break;
            }
            notified.await;
        }
        if self.unobserved() == unobserved_before {
            ReapOutcome::Observed
        } else {
            ReapOutcome::Unobserved
        }
    }
}

/// The process-wide barrier every Monty helper guard registers with.
static CHILD_REAPING: OnceLock<ReapBarrier> = OnceLock::new();

/// The process-wide barrier, created on first use.
fn child_reaping() -> &'static ReapBarrier {
    CHILD_REAPING.get_or_init(ReapBarrier::new)
}

/// One detached reaper's registration.
///
/// Dropping it always clears the live registration: a reaper task dropped by
/// a shutting-down runtime never reaches its own cleanup, and leaving the
/// count raised would hang every later shutdown in this process.
pub(crate) struct ReaperRegistration {
    state: Arc<BarrierState>,
    observed: bool,
}

impl ReaperRegistration {
    /// Register a process-wide reaper before its task is spawned.
    pub(crate) fn started() -> Self {
        child_reaping().start()
    }

    /// End the registration, reporting whether the child's exit was observed.
    ///
    /// An unobserved exit is recorded so the waiter can refuse to report a
    /// completed shutdown for it.
    pub(crate) fn finish(mut self, observed: bool) {
        self.observed = observed;
    }
}

impl Drop for ReaperRegistration {
    fn drop(&mut self) {
        // A registration dropped without an observed exit belonged to a task
        // that was cancelled or whose wait failed, so its child's exit was
        // never observed either.
        if !self.observed {
            self.state.unobserved.fetch_add(1, Ordering::SeqCst);
        }
        self.state.live.fetch_sub(1, Ordering::SeqCst);
        self.state.reaped.notify_waiters();
    }
}

/// The outcome of waiting for every detached reaper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReapOutcome {
    /// Every reaper that finished during the wait observed its child's exit.
    Observed,
    /// At least one child's exit was never observed.
    Unobserved,
}

/// The process-wide unobserved-exit count before cancellation starts.
pub(crate) fn unobserved_baseline() -> usize {
    child_reaping().unobserved()
}

/// Wait for the process-wide reapers, reporting exits missed since `baseline`.
pub(crate) async fn wait_for_reaped_children_since(baseline: usize) -> ReapOutcome {
    child_reaping().wait_since(baseline).await
}

#[cfg(test)]
mod tests {
    //! A barrier covers its registered reapers, reports unobserved exits,
    //! and costs nothing when idle. Each test uses its own barrier.

    use super::*;
    use std::time::Duration;

    /// The barrier waits for a registered reaper that observed its exit.
    #[tokio::test]
    async fn waiting_covers_an_observed_reaper() {
        let barrier = ReapBarrier::new();
        let registration = barrier.start();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            registration.finish(true);
        });

        assert_eq!(
            barrier.wait_since(barrier.unobserved()).await,
            ReapOutcome::Observed
        );
    }

    /// An unobserved exit during the wait is reported as such.
    #[tokio::test]
    async fn an_unobserved_exit_is_reported() {
        let barrier = ReapBarrier::new();
        let registration = barrier.start();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            registration.finish(false);
        });

        assert_eq!(
            barrier.wait_since(barrier.unobserved()).await,
            ReapOutcome::Unobserved
        );
    }

    /// A failure after the baseline but before the wait is reported.
    ///
    /// Shutdown captures the baseline before cancelling work, then aborts and
    /// awaits the tasks; a reaper can fail in that window before the wait
    /// begins, and must still fail the shutdown.
    #[tokio::test]
    async fn a_failure_after_the_baseline_is_reported_before_the_wait_begins() {
        let barrier = ReapBarrier::new();
        let baseline = barrier.unobserved();
        barrier.start().finish(false);

        assert_eq!(barrier.wait_since(baseline).await, ReapOutcome::Unobserved);
    }

    /// An earlier unobserved exit does not fail a later wait.
    #[tokio::test]
    async fn an_earlier_unobserved_exit_does_not_fail_a_later_wait() {
        let barrier = ReapBarrier::new();
        barrier.start().finish(false);

        assert_eq!(
            barrier.wait_since(barrier.unobserved()).await,
            ReapOutcome::Observed
        );
    }

    /// Dropping a reaper's task clears its registration.
    #[tokio::test]
    async fn a_dropped_reaper_task_clears_its_registration() {
        let barrier = ReapBarrier::new();
        let task = {
            let registration = barrier.start();
            tokio::spawn(async move {
                let _registration = registration;
                std::future::pending::<()>().await;
            })
        };
        tokio::task::yield_now().await;
        task.abort();
        let _ = task.await;

        // The dropped registration counts as an earlier unobserved exit; the
        // wait itself must not hang on a live count the task can never clear.
        assert_eq!(
            barrier.wait_since(barrier.unobserved()).await,
            ReapOutcome::Observed
        );
    }

    /// A runtime teardown cannot leave a barrier raised.
    #[test]
    fn a_runtime_dropped_with_a_live_reaper_clears_its_registration() {
        let barrier = ReapBarrier::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build a runtime");
        runtime.block_on({
            let registration = barrier.start();
            async move {
                tokio::spawn(async move {
                    let _registration = registration;
                    std::future::pending::<()>().await;
                });
                tokio::task::yield_now().await;
            }
        });
        drop(runtime);

        let waiter = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build a waiter runtime");
        waiter.block_on(async {
            let outcome = tokio::time::timeout(Duration::from_secs(5), barrier.wait())
                .await
                .expect("a dropped reaper must not leave the barrier raised");
            assert_eq!(outcome, ReapOutcome::Observed);
        });
    }

    /// The barrier returns immediately when nothing is registered.
    #[tokio::test]
    async fn waiting_returns_without_reapers() {
        assert_eq!(ReapBarrier::new().wait().await, ReapOutcome::Observed);
    }
}
