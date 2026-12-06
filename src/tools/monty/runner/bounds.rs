//! Bounded text helpers shared by the supervisor's protocol paths.

/// Truncates an operator-facing message to a bounded size on a character
/// boundary.
pub(super) fn truncate(message: String) -> String {
    const MAX: usize = crate::tools::monty::MAX_DIAGNOSTIC_BYTES;
    if message.len() <= MAX {
        return message;
    }
    let marker = crate::tools::monty::TRUNCATION_MARKER;
    let cut = floor_char_boundary(&message, MAX - marker.len());
    format!("{}{marker}", &message[..cut])
}

/// Appends `text` to `output` without exceeding `limit` bytes.
pub(super) fn append_bounded(output: &mut String, text: &str, limit: usize) {
    let remaining = limit.saturating_sub(output.len());
    if remaining == 0 {
        return;
    }
    let cut = floor_char_boundary(text, remaining.min(text.len()));
    output.push_str(&text[..cut]);
}

/// The largest character boundary at or below `index`.
fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[cfg(test)]
mod tests {
    //! Both helpers stop at the byte limit on a character boundary.

    use super::*;

    #[test]
    fn truncate_keeps_a_short_message_unchanged() {
        assert_eq!(truncate("short".to_string()), "short");
    }

    #[test]
    fn truncate_cuts_a_long_message_on_a_character_boundary() {
        let long = format!("{}x", "é".repeat(8 * 1024 / 2));
        assert!(long.len() > 8 * 1024);
        let truncated = truncate(long);
        assert!(truncated.len() <= 8 * 1024);
        assert!(truncated.ends_with(crate::tools::monty::TRUNCATION_MARKER));
        let body = truncated
            .strip_suffix(crate::tools::monty::TRUNCATION_MARKER)
            .expect("the marker is present");
        assert!(body.chars().all(|character| character == 'é'));
    }

    #[test]
    fn append_bounded_stops_at_the_limit_on_a_boundary() {
        let mut output = "ab".to_string();
        append_bounded(&mut output, "ééé", 4);
        assert_eq!(output, "abé");
        assert_eq!(output.len(), 4);
    }

    #[test]
    fn append_bounded_is_a_no_op_at_the_limit() {
        let mut output = "abcd".to_string();
        append_bounded(&mut output, "e", 4);
        assert_eq!(output, "abcd");
    }
}
