//! Process-wide barrier for children whose reaping outlives the run future.
//!
//! A cancelled run cannot await the child's exit in `Drop`, so the guard hands
//! the wait to a detached reaper. Shutdown must not report completion while a
//! helper may still be exiting: the reaper registers here before it starts, and
//! a waiter blocks until every registered reaper has finished.

use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::Notify;

/// Detached reapers that have started and not yet finished.
static LIVE_REAPERS: AtomicUsize = AtomicUsize::new(0);

/// Wakes waiters after a reaper finishes.
static REAPED: Notify = Notify::const_new();

/// Register a detached reaper before it is spawned.
pub(crate) fn reaper_started() {
    LIVE_REAPERS.fetch_add(1, Ordering::SeqCst);
}

/// Mark a registered reaper finished, after it has released its admission.
pub(crate) fn reaper_finished() {
    LIVE_REAPERS.fetch_sub(1, Ordering::SeqCst);
    REAPED.notify_waiters();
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
    use super::*;
    use std::time::Duration;

    /// The barrier waits for a registered reaper to finish.
    #[tokio::test]
    async fn waiting_covers_a_registered_reaper() {
        reaper_started();
        tokio::spawn(async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            reaper_finished();
        });

        wait_for_reaped_children().await;
    }

    /// The barrier returns immediately when nothing is registered.
    #[tokio::test]
    async fn waiting_returns_without_reapers() {
        wait_for_reaped_children().await;
    }
}
