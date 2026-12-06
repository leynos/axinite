//! Process-wide barrier for children whose reaping outlives the run future.
//!
//! A cancelled run cannot await the child's exit in `Drop`, so the guard hands
//! the wait to a detached reaper. Shutdown must not report completion while a
//! helper may still be exiting: the reaper registers here before it starts, and
//! a waiter blocks until every registered reaper has finished or its task was
//! dropped.

use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::Notify;

/// Detached reapers that have started and not yet finished.
static LIVE_REAPERS: AtomicUsize = AtomicUsize::new(0);

/// Wakes waiters after a reaper finishes or its task is dropped.
static REAPED: Notify = Notify::const_new();

/// One detached reaper's registration.
///
/// Dropping it always clears the registration: a reaper task dropped by a
/// shutting-down runtime never reaches its own cleanup, and leaving the count
/// raised would hang every later shutdown in this process.
pub(crate) struct ReaperRegistration;

impl ReaperRegistration {
    /// Register a reaper before its task is spawned.
    pub(crate) fn started() -> Self {
        LIVE_REAPERS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for ReaperRegistration {
    fn drop(&mut self) {
        LIVE_REAPERS.fetch_sub(1, Ordering::SeqCst);
        REAPED.notify_waiters();
    }
}

/// Wait until no detached reaper remains registered.
///
/// Callers must first drop or await every task that can create a reaper;
/// otherwise a reaper may register after the count was observed as zero.
pub(crate) async fn wait_for_reaped_children() {
    loop {
        let notified = REAPED.notified();
        tokio::pin!(notified);
        // Register before the load so a finish between the two cannot be lost.
        notified.as_mut().enable();
        if LIVE_REAPERS.load(Ordering::SeqCst) == 0 {
            return;
        }
        notified.await;
    }
}

#[cfg(test)]
mod tests {
    //! The barrier covers registered reapers and costs nothing when idle.

    use super::*;
    use std::time::Duration;

    /// The barrier waits for a registered reaper to finish.
    #[tokio::test]
    async fn waiting_covers_a_registered_reaper() {
        let registration = ReaperRegistration::started();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(registration);
        });

        wait_for_reaped_children().await;
    }

    /// Dropping a reaper's task clears its registration.
    #[tokio::test]
    async fn a_dropped_reaper_task_clears_its_registration() {
        let task = tokio::spawn(async {
            let _registration = ReaperRegistration::started();
            std::future::pending::<()>().await;
        });
        tokio::task::yield_now().await;
        task.abort();
        let _ = task.await;

        wait_for_reaped_children().await;
    }

    /// The barrier returns immediately when nothing is registered.
    #[tokio::test]
    async fn waiting_returns_without_reapers() {
        wait_for_reaped_children().await;
    }
}
