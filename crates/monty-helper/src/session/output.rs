//! Bounded diagnostic and guest-output helpers.

use monty_protocol::TRUNCATION_MARKER;

/// Longest diagnostic message the helper sends.
pub(super) const MAX_MESSAGE_BYTES: usize = 8 * 1024;

/// Truncates a diagnostic to the helper's message ceiling.
///
/// The cut is marked explicitly: the parent must be able to tell that a
/// message was shortened, because a cut can land inside a caller-marked
/// sensitive value and leave a prefix that exact replacement cannot match.
pub(super) fn truncate(message: &str) -> String {
    if message.len() <= MAX_MESSAGE_BYTES {
        return message.to_owned();
    }
    let mut end = MAX_MESSAGE_BYTES - TRUNCATION_MARKER.len();
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{TRUNCATION_MARKER}", &message[..end])
}

/// Splits `text` at or before `limit`, on a character boundary.
///
/// Returns an empty prefix when the first character alone exceeds `limit`.
pub(super) fn split_prefix(text: &str, limit: usize) -> (&str, &str) {
    if text.len() <= limit {
        return (text, "");
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.split_at(end)
}

/// Remaining guest-output bytes for one run.
pub(super) struct OutputBudget {
    remaining: usize,
}

impl OutputBudget {
    pub(super) fn new(limit: usize) -> Self {
        Self { remaining: limit }
    }

    pub(super) fn remaining(&self) -> usize {
        self.remaining
    }

    pub(super) fn consume(&mut self, bytes: usize) {
        self.remaining = self.remaining.saturating_sub(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_respects_utf8_boundaries_and_marks_the_cut() {
        let message = "é".repeat(MAX_MESSAGE_BYTES);
        let truncated = truncate(&message);
        assert!(truncated.len() <= MAX_MESSAGE_BYTES);
        assert!(truncated.ends_with(TRUNCATION_MARKER));
    }

    #[test]
    fn short_messages_are_unchanged() {
        assert_eq!(truncate("short"), "short");
        assert!(!truncate("short").contains(TRUNCATION_MARKER));
    }

    #[test]
    fn split_prefix_never_splits_a_character() {
        let text = "aé";
        let (head, tail) = split_prefix(text, 2);
        assert_eq!(head, "a");
        assert_eq!(tail, "é");
    }

    #[test]
    fn split_prefix_returns_empty_when_a_character_exceeds_the_limit() {
        let (head, tail) = split_prefix("é", 1);
        assert!(head.is_empty());
        assert_eq!(tail, "é");
    }

    #[test]
    fn output_budget_saturates() {
        let mut budget = OutputBudget::new(4);
        budget.consume(10);
        assert_eq!(budget.remaining(), 0);
    }
}
