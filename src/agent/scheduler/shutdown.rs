//! Job stopping, cancellation persistence, and shutdown.
//!
//! Implements graceful stop of individual jobs, bulk shutdown via
//! `stop_all`, and cleanup of finished jobs and sub-tasks.

use std::time::Duration;

use tokio::sync::mpsc;
use uuid::Uuid;

use super::{Scheduler, WorkerMessage};
use crate::context::JobState;
use crate::error::JobError;
use crate::tools::child_reaping::ReapOutcome;

const STOP_GRACE_PERIOD: Duration = Duration::from_millis(500);

/// Removes and returns the keys of map entries matching `predicate`.
fn remove_where<T>(
    map: &mut std::collections::HashMap<Uuid, T>,
    predicate: impl Fn(&T) -> bool,
) -> Vec<Uuid> {
    let matched: Vec<Uuid> = map
        .iter()
        .filter(|(_, value)| predicate(value))
        .map(|(id, _)| *id)
        .collect();
    for id in &matched {
        map.remove(id);
    }
    matched
}

impl Scheduler {
    async fn stop_in_memory(&self, job_id: Uuid, reason: &str) -> Result<(), JobError> {
        let tx = {
            let jobs = self.jobs.read().await;
            match jobs.get(&job_id) {
                Some(scheduled) => scheduled.tx.clone(),
                None => return Err(JobError::NotFound { id: job_id }),
            }
        };

        self.send_stop_signal(job_id, tx).await;

        // Give the worker a bounded window to observe the stop signal and
        // finish in-flight cleanup before we transition its state.
        tokio::time::sleep(STOP_GRACE_PERIOD).await;

        self.transition_to_cancelled(job_id, reason).await?;
        self.pin_cancel_persist_and_abort(job_id).await;
        Ok(())
    }

    async fn send_stop_signal(&self, job_id: Uuid, tx: mpsc::Sender<WorkerMessage>) {
        match tokio::time::timeout(
            tokio::time::Duration::from_secs(5),
            tx.send(WorkerMessage::Stop),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(
                    job_id = %job_id,
                    reason = %error,
                    "Failed to send stop signal to worker"
                );
            }
            Err(_) => {
                tracing::warn!(
                    job_id = %job_id,
                    timeout_seconds = 5_u64,
                    "Timed out sending stop signal to worker"
                );
            }
        }
    }

    async fn transition_to_cancelled(&self, job_id: Uuid, reason: &str) -> Result<(), JobError> {
        self.context_manager
            .update_context(job_id, |ctx| {
                let current_state = ctx.state;
                if current_state == JobState::Cancelled {
                    return Ok(());
                }
                ctx.transition_to(JobState::Cancelled, Some(reason.to_string()))
                    .map_err(|_| current_state)
            })
            .await?
            .map_err(|from_state| JobError::InvalidTransition {
                id: job_id,
                from_state,
                target: JobState::Cancelled,
            })?;

        Ok(())
    }

    async fn persist_cancelled_status(&self, job_id: Uuid, reason: &str) -> Result<(), JobError> {
        if let Some(ref store) = self.store {
            store
                .update_job_status(job_id, JobState::Cancelled, Some(reason))
                .await
                .map_err(|e| JobError::PersistenceError {
                    id: job_id,
                    reason: e.to_string(),
                })?;
        }

        Ok(())
    }

    async fn pin_cancel_persist_and_abort(&self, job_id: Uuid) {
        let mut jobs = self.jobs.write().await;
        if let Some(scheduled) = jobs.get_mut(&job_id) {
            scheduled.pending_cancel_persist = true;
            if !scheduled.handle.is_finished() {
                scheduled.handle.abort();
            }
        }
    }

    fn should_persist_cancelled_after_timeout(state: JobState) -> bool {
        state == JobState::Cancelled || state.can_transition_to(JobState::Cancelled)
    }

    /// Handle the case where a graceful in-memory stop timed out during
    /// `stop_all`.
    ///
    /// Attempts to force the job to `Cancelled` via
    /// `transition_to_cancelled`, then persists and finalizes if the
    /// transition succeeds. Logs an appropriate warning for each failure
    /// mode.
    async fn handle_stop_timeout(
        &self,
        job_id: Uuid,
        reason: &str,
        stop_timeout: tokio::time::Duration,
    ) {
        tracing::warn!(
            job_id = %job_id,
            timeout_seconds = stop_timeout.as_secs(),
            "Timed out stopping job during shutdown"
        );
        match self.transition_to_cancelled(job_id, reason).await {
            Ok(()) => {
                self.pin_cancel_persist_and_abort(job_id).await;
                self.persist_then_finalize(
                    job_id,
                    reason,
                    "Failed to persist cancellation after shutdown timeout",
                )
                .await;
            }
            Err(JobError::InvalidTransition { from_state, .. })
                if !Self::should_persist_cancelled_after_timeout(from_state) =>
            {
                tracing::warn!(
                    job_id = %job_id,
                    state = %from_state,
                    "Skipping cancellation persistence after shutdown timeout because the job state no longer permits cancellation"
                );
            }
            Err(error) => {
                tracing::warn!(
                    job_id = %job_id,
                    %error,
                    "Failed to cancel job after shutdown timeout"
                );
            }
        }
    }

    /// Persists the cancelled status and, on success, finalizes the stop.
    ///
    /// Persistence failures are logged with `failure_message` rather than
    /// propagated, leaving the job pinned for later persistence.
    async fn persist_then_finalize(&self, job_id: Uuid, reason: &str, failure_message: &str) {
        if let Err(error) = self.persist_cancelled_status(job_id, reason).await {
            tracing::warn!(
                job_id = %job_id,
                %error,
                "{}",
                failure_message
            );
        } else {
            self.finalize_stop(job_id).await;
        }
    }

    async fn finalize_stop(&self, job_id: Uuid) {
        let mut jobs = self.jobs.write().await;
        if let Some(scheduled) = jobs.get(&job_id)
            && !scheduled.handle.is_finished()
        {
            scheduled.handle.abort();
        }
        jobs.remove(&job_id);
        tracing::info!("Stopped job {}", job_id);
    }

    /// Stop a running job.
    pub async fn stop(&self, job_id: Uuid, reason: &str) -> Result<(), JobError> {
        self.stop_in_memory(job_id, reason).await?;
        self.persist_cancelled_status(job_id, reason).await?;
        self.finalize_stop(job_id).await;

        Ok(())
    }

    /// Clean up finished jobs and subtasks.
    pub async fn cleanup_finished(&self) {
        self.cleanup_finished_jobs().await;
        self.cleanup_finished_subtasks().await;
    }

    /// Removes finished jobs that have no pending cancellation persistence.
    async fn cleanup_finished_jobs(&self) {
        let mut jobs = self.jobs.write().await;
        for id in remove_where(&mut jobs, |scheduled| {
            scheduled.handle.is_finished() && !scheduled.pending_cancel_persist
        }) {
            tracing::debug!("Cleaned up finished job {}", id);
        }
    }

    /// Removes sub-tasks whose handles have finished.
    async fn cleanup_finished_subtasks(&self) {
        let mut subtasks = self.subtasks.write().await;
        for id in remove_where(&mut subtasks, |scheduled| scheduled.handle.is_finished()) {
            tracing::trace!("Cleaned up finished subtask {}", id);
        }
    }

    /// Stop all jobs and sub-tasks.
    ///
    /// The outcome reports whether every helper that was exiting during
    /// shutdown had its exit observed; a caller must not report a completed
    /// shutdown on [`ReapOutcome::Unobserved`].
    pub async fn stop_all(&self) -> crate::agent::ShutdownOutcome {
        // Take the baseline before any work is cancelled: a reaper can fail
        // while jobs are stopping, before subtask shutdown begins.
        let baseline = crate::tools::child_reaping::unobserved_baseline();
        self.stop_all_jobs().await;
        match self.stop_all_subtasks(baseline).await {
            ReapOutcome::Observed => crate::agent::ShutdownOutcome::Observed,
            ReapOutcome::Unobserved => crate::agent::ShutdownOutcome::Unobserved,
        }
    }

    /// Stop every job, persisting each cancellation.
    async fn stop_all_jobs(&self) {
        let job_ids: Vec<Uuid> = self.jobs.read().await.keys().cloned().collect();
        let stop_timeout = tokio::time::Duration::from_secs(5);
        let stop_reason = "Stopped by scheduler";
        let stop_futures = job_ids.into_iter().map(|job_id| async move {
            (
                job_id,
                tokio::time::timeout(stop_timeout, self.stop_in_memory(job_id, stop_reason)).await,
            )
        });

        for (job_id, result) in futures::future::join_all(stop_futures).await {
            match result {
                Ok(Ok(())) => {
                    self.persist_then_finalize(
                        job_id,
                        stop_reason,
                        "Failed to persist cancellation during shutdown",
                    )
                    .await;
                }
                Ok(Err(error)) => {
                    tracing::warn!(job_id = %job_id, %error, "Failed to stop job during shutdown");
                }
                Err(_) => {
                    self.handle_stop_timeout(job_id, stop_reason, stop_timeout)
                        .await;
                }
            }
        }
    }

    /// Stop every sub-task and wait for its helper to be reaped.
    ///
    /// Each handle is aborted and then awaited, so every cancelled run has
    /// dropped its child guard and registered its detached reaper. Only then
    /// is the process-wide reaping barrier awaited: a helper that outlives
    /// shutdown would otherwise be reported as reaped on evidence nobody
    /// obtained.
    async fn stop_all_subtasks(&self, baseline: usize) -> ReapOutcome {
        let handles: Vec<_> = self
            .subtasks
            .write()
            .await
            .drain()
            .map(|(_, scheduled)| scheduled.handle)
            .collect();
        for handle in &handles {
            handle.abort();
        }
        for handle in handles {
            let _ = handle.await;
        }
        crate::tools::child_reaping::wait_for_reaped_children_since(baseline).await
    }
}
