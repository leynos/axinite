//! Overlap-safe redaction of caller-marked sensitive values.
//!
//! Sequential replacement can destroy a later match and leave its suffix
//! visible, so matches are found against the original text and overlapping
//! ranges are replaced as one.

/// Replace every occurrence of every non-empty form with `[REDACTED]`.
pub(crate) fn redact_overlapping(text: &str, forms: &[String]) -> String {
    let forms: Vec<&str> = forms
        .iter()
        .map(String::as_str)
        .filter(|form| !form.is_empty())
        .collect();
    if forms.is_empty() {
        return text.to_string();
    }
    redact_ranges(text, &merge_ranges(match_ranges(text, &forms)))
}

/// Every occurrence of every form, as byte ranges of the original text.
///
/// Occurrences may overlap; advancing by one character after each match finds
/// all of them, including one starting inside the previous match.
fn match_ranges(text: &str, forms: &[&str]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    for form in forms {
        let mut start = 0;
        while let Some(found) = text[start..].find(form) {
            let begin = start + found;
            ranges.push((begin, begin + form.len()));
            start = begin + text[begin..].chars().next().map_or(1, char::len_utf8);
        }
    }
    ranges
}

/// Merge overlapping or touching byte ranges, in order.
fn merge_ranges(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        if merged.last().is_some_and(|last| start <= last.1) {
            if let Some(last) = merged.last_mut() {
                last.1 = last.1.max(end);
            }
            continue;
        }
        merged.push((start, end));
    }
    merged
}

/// Replace each merged range with one redaction marker.
fn redact_ranges(text: &str, ranges: &[(usize, usize)]) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut cursor = 0;
    for (start, end) in ranges {
        clean.push_str(&text[cursor..*start]);
        clean.push_str("[REDACTED]");
        cursor = *end;
    }
    clean.push_str(&text[cursor..]);
    clean
}

#[cfg(test)]
mod tests {
    //! Overlapping matches merge; disjoint matches stay separate.

    use super::*;

    /// Overlapping values are replaced as one range.
    #[test]
    fn overlapping_forms_are_redacted_together() {
        let forms = vec!["ABCDEF-SECRET".to_string(), "SECRET-TOKEN".to_string()];

        assert_eq!(
            redact_overlapping("ABCDEF-SECRET-TOKEN", &forms),
            "[REDACTED]"
        );
    }

    /// A value contained in another is removed whole.
    #[test]
    fn a_contained_form_is_redacted_whole() {
        let forms = vec!["ABCDEF".to_string(), "ABCDEF-SECRET".to_string()];

        assert_eq!(
            redact_overlapping("x ABCDEF-SECRET y", &forms),
            "x [REDACTED] y"
        );
    }

    /// Disjoint values keep their separating text.
    #[test]
    fn disjoint_forms_keep_the_text_between_them() {
        let forms = vec!["TOKEN".to_string(), "SECRET".to_string()];

        assert_eq!(
            redact_overlapping("TOKEN and SECRET", &forms),
            "[REDACTED] and [REDACTED]"
        );
    }

    /// An empty form list leaves the text alone.
    #[test]
    fn no_forms_leave_the_text_unchanged() {
        assert_eq!(redact_overlapping("unchanged", &[]), "unchanged");
    }
}
