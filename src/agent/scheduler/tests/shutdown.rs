//! Scheduler shutdown outcome tests: observed and unobserved helper exits.

use super::*;

/// Shutdown refuses to report an observed reap when a helper exit was missed.
#[tokio::test]
async fn stop_all_reports_an_unobserved_helper_exit() {
    let _gate = REAPING_GATE.lock().await;
    let scheduler = make_test_scheduler(0);
    let registration = crate::tools::child_reaping::ReaperRegistration::started();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        registration.finish(false);
    });

    assert_eq!(
        scheduler.stop_all().await,
        crate::agent::ShutdownOutcome::Unobserved
    );
}

/// Shutdown reports an observed reap when no helper exit was missed.
#[tokio::test]
async fn stop_all_reports_an_observed_shutdown() {
    let _gate = REAPING_GATE.lock().await;
    let scheduler = make_test_scheduler(0);

    assert_eq!(
        scheduler.stop_all().await,
        crate::agent::ShutdownOutcome::Observed
    );
}

/// A reaper that fails while jobs are stopping is not a clean shutdown.
///
/// Time is paused, so `stop_all_jobs` cannot leave its grace-period sleep
/// until this test advances the clock. The test waits for the scheduler's own
/// `WorkerMessage::Stop` handshake, completes the unobserved failure, and only
/// then advances time. That proves the failure lands after the baseline and
/// before job shutdown can return; moving the baseline after `stop_all_jobs`
/// makes this test return `Observed` and fail.
#[tokio::test(start_paused = true)]
async fn stop_all_reports_a_failure_during_job_shutdown() {
    let _gate = REAPING_GATE.lock().await;
    let scheduler = make_test_scheduler(0);
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let handle = tokio::spawn(async {
        tokio::time::sleep(Duration::from_secs(60)).await;
    });
    scheduler.jobs.write().await.insert(
        uuid::Uuid::new_v4(),
        ScheduledJob {
            handle,
            tx,
            pending_cancel_persist: false,
        },
    );

    let registration = crate::tools::child_reaping::ReaperRegistration::started();
    let stop_all = tokio::spawn(async move { scheduler.stop_all().await });

    // The scheduler's first shutdown action is this stop signal.
    rx.recv()
        .await
        .expect("the scheduler should send a stop signal");
    registration.finish(false);

    for _ in 0..50 {
        if stop_all.is_finished() {
            break;
        }
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_millis(100)).await;
    }
    let outcome = stop_all.await.expect("the stop_all task should not panic");
    assert_eq!(outcome, crate::agent::ShutdownOutcome::Unobserved);
}
