//! Comprehensive tests for job-state transitions, lifecycle helpers, token
//! budgeting, and `stuck_since()` timestamp tracking.

use super::*;
use rand::{Rng, SeedableRng, rngs::StdRng};
use rstest::rstest;

#[test]
fn test_valid_state_transitions() {
    assert!(JobState::Pending.can_transition_to(JobState::InProgress));
    assert!(JobState::InProgress.can_transition_to(JobState::Completed));
}

#[test]
fn test_invalid_state_transitions() {
    assert!(!JobState::Completed.can_transition_to(JobState::Pending));
    assert!(!JobState::Accepted.can_transition_to(JobState::InProgress));
}

#[rstest]
#[case(JobState::Accepted, true)]
#[case(JobState::Failed, true)]
#[case(JobState::Cancelled, true)]
#[case(JobState::InProgress, false)]
#[case(JobState::Pending, false)]
#[case(JobState::Completed, false)]
#[case(JobState::Submitted, false)]
#[case(JobState::Stuck, false)]
fn test_terminal_states(#[case] state: JobState, #[case] expected: bool) {
    assert_eq!(state.is_terminal(), expected);
}

#[rstest]
#[case("pending", JobState::Pending)]
#[case("in_progress", JobState::InProgress)]
#[case("completed", JobState::Completed)]
#[case("submitted", JobState::Submitted)]
#[case("accepted", JobState::Accepted)]
#[case("failed", JobState::Failed)]
#[case("stuck", JobState::Stuck)]
#[case("cancelled", JobState::Cancelled)]
fn test_job_state_from_str_parses_known_values(#[case] input: &str, #[case] expected: JobState) {
    let parsed = input
        .parse::<JobState>()
        .expect("failed to parse JobState from test input");
    assert_eq!(parsed, expected, "failed to parse '{input}'");
}

#[test]
fn test_job_state_from_str_rejects_unknown_values() {
    assert!("unknown".parse::<JobState>().is_err());
}

#[test]
fn test_job_context_transitions() {
    let mut ctx = JobContext::new("Test", "Test job");
    assert_eq!(ctx.state, JobState::Pending);

    ctx.transition_to(JobState::InProgress, None)
        .expect("failed to transition to InProgress");
    assert_eq!(ctx.state, JobState::InProgress);
    assert!(ctx.started_at.is_some());

    ctx.transition_to(JobState::Completed, Some("Done".to_string()))
        .expect("failed to transition to Completed");
    assert_eq!(ctx.state, JobState::Completed);
}

#[test]
fn test_transition_history_capped() {
    let mut ctx = JobContext::new("Test", "Transition cap test");
    // Cycle through Pending -> InProgress -> Stuck -> InProgress -> Stuck ...
    ctx.transition_to(JobState::InProgress, None)
        .expect("failed to transition to InProgress");
    for i in 0..250 {
        ctx.mark_stuck(format!("stuck {}", i))
            .expect("failed to mark context as stuck");
        ctx.attempt_recovery().expect("failed to attempt recovery");
    }
    // 1 initial + 250*2 = 501 transitions, should be capped at 200
    assert_eq!(
        ctx.transitions.len(),
        200,
        "transitions should be capped at exactly 200"
    );
}

#[test]
fn test_add_tokens_within_budget_is_accepted() {
    let mut ctx = JobContext::new("Test", "Budget test");
    ctx.max_tokens = 1000;
    assert!(ctx.add_tokens(500).is_ok());
    assert_eq!(ctx.total_tokens_used, 500);
}

#[test]
fn test_add_tokens_exceeding_budget_errors_but_still_records() {
    let mut ctx = JobContext::new("Test", "Budget test");
    ctx.max_tokens = 1000;
    ctx.add_tokens(500)
        .expect("failed to add tokens to ctx during token-budget test");
    assert!(ctx.add_tokens(600).is_err());
    assert_eq!(ctx.total_tokens_used, 1100); // tokens still recorded
}

#[test]
fn test_add_tokens_unlimited() {
    let mut ctx = JobContext::new("Test", "No budget");
    // max_tokens = 0 means unlimited
    assert!(ctx.add_tokens(1_000_000).is_ok());
}

#[test]
fn test_budget_exceeded() {
    let mut ctx = JobContext::new("Test", "Money test");
    ctx.budget = Some(Decimal::new(100, 0)); // $100
    assert!(!ctx.budget_exceeded());
    ctx.add_cost(Decimal::new(50, 0));
    assert!(!ctx.budget_exceeded());
    ctx.add_cost(Decimal::new(60, 0));
    assert!(ctx.budget_exceeded());
}

#[test]
fn test_budget_exceeded_none() {
    let ctx = JobContext::new("Test", "No budget");
    assert!(!ctx.budget_exceeded()); // No budget = never exceeded
}

#[test]
fn test_stuck_recovery() {
    let mut ctx = JobContext::new("Test", "Test job");
    ctx.transition_to(JobState::InProgress, None)
        .expect("transition_to failed");
    ctx.mark_stuck("Timed out").expect("mark_stuck failed");
    assert_eq!(ctx.state, JobState::Stuck);

    ctx.attempt_recovery().expect("attempt_recovery failed");
    assert_eq!(ctx.state, JobState::InProgress);
    assert_eq!(ctx.repair_attempts, 1);
}

#[test]
fn test_stuck_since_returns_none_when_job_was_never_stuck() {
    let mut ctx = JobContext::new("Test", "Test job");
    ctx.transition_to(JobState::InProgress, None)
        .expect("failed to transition JobContext to InProgress");

    assert_eq!(ctx.stuck_since(), None);
}

#[test]
fn test_stuck_since_returns_latest_stuck_transition() {
    let mut ctx = JobContext::new("Test", "Test job");
    ctx.transition_to(JobState::InProgress, None)
        .expect("transition_to failed");
    let first_stuck_at = ctx.created_at + chrono::Duration::seconds(1);
    let second_stuck_at = first_stuck_at + chrono::Duration::seconds(1);

    ctx.mark_stuck("First stall").expect("mark_stuck failed");
    ctx.transitions
        .last_mut()
        .expect("first stuck transition should exist")
        .timestamp = first_stuck_at;
    ctx.attempt_recovery().expect("attempt_recovery failed");
    ctx.mark_stuck("Second stall").expect("mark_stuck failed");
    ctx.transitions
        .last_mut()
        .expect("second stuck transition should exist")
        .timestamp = second_stuck_at;

    assert_eq!(ctx.stuck_since(), Some(second_stuck_at));
}

/// A randomly chosen, state-valid transition for the simulation below.
enum RandomStep {
    Start,
    Stall,
    Recover,
}

/// Map a random choice to a transition valid for the current state.
///
/// Choices that are invalid for the current `JobState` map to `None` and
/// are intentionally skipped by the caller.
fn choose_random_step(choice: u8, state: &JobState) -> Option<RandomStep> {
    match (choice, state) {
        (0, JobState::Pending) => Some(RandomStep::Start),
        (1, JobState::InProgress) => Some(RandomStep::Stall),
        (2, JobState::Stuck) => Some(RandomStep::Recover),
        _ => None,
    }
}

/// Simulate random `JobContext` and `JobState` transitions with `StdRng`.
fn apply_random_step(
    ctx: &mut JobContext,
    rng: &mut StdRng,
    case_idx: usize,
    step: usize,
) -> anyhow::Result<()> {
    let Some(step_kind) = choose_random_step(rng.gen_range(0..4), &ctx.state) else {
        return Ok(());
    };
    match step_kind {
        RandomStep::Start => ctx
            .transition_to(JobState::InProgress, None)
            .map(|_| ())
            .map_err(|e| anyhow::anyhow!("failed to transition to InProgress: {e}")),
        RandomStep::Stall => ctx
            .mark_stuck(format!("stall-{case_idx}-{step}"))
            .map(|_| ())
            .map_err(|e| anyhow::anyhow!("failed to mark context as stuck: {e}")),
        RandomStep::Recover => ctx
            .attempt_recovery()
            .map(|_| ())
            .map_err(|e| anyhow::anyhow!("failed to attempt recovery: {e}")),
    }
}

#[test]
fn test_stuck_since_matches_latest_stuck_transition_across_bounded_sequences() {
    let mut rng = StdRng::seed_from_u64(0x5EED_5EED);

    for sequence_len in 0..=32 {
        for case_idx in 0..32 {
            let mut ctx = JobContext::new("Test", "Randomized stuck_since test");

            for step in 0..sequence_len {
                apply_random_step(&mut ctx, &mut rng, case_idx, step)
                    .expect("random step should apply a valid transition");
            }

            let expected = ctx
                .transitions
                .iter()
                .rev()
                .find(|t| t.to == JobState::Stuck)
                .map(|t| t.timestamp);

            assert_eq!(
                ctx.stuck_since(),
                expected,
                concat!(
                    "stuck_since invariant failed for ",
                    "sequence_len={}, case_idx={}"
                ),
                sequence_len,
                case_idx
            );
        }
    }
}

#[test]
fn tool_authority_downsasts_only_the_matching_type() {
    #[derive(Debug)]
    struct Left;
    #[derive(Debug)]
    struct Right;

    let authority = ToolAuthority::new(Arc::new(Left));
    assert!(authority.downcast::<Left>().is_some());
    assert!(authority.downcast::<Right>().is_none());
    assert!(ToolAuthority::default().downcast::<Left>().is_none());
}
