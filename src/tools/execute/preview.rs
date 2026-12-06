//! Preview redaction for tool results.

/// Remove a call's sensitive parameter values from display text.
///
/// A status preview must not repeat a value the caller marked sensitive, even
/// when the tool itself echoed it. Values shorter than four characters cannot
/// be replaced without mangling ordinary prose, so the preview is withheld
/// (`None`) when one is present.
pub fn preview_without_sensitive_values(
    text: &str,
    params: &serde_json::Value,
    sensitive: &[&str],
) -> Option<String> {
    let values = sensitive_values(params, sensitive);
    if values.iter().any(|value| is_unredactable(value)) {
        return None;
    }
    Some(redact_values(text, &values))
}

/// Every scalar leaf of the named sensitive parameters.
fn sensitive_values(params: &serde_json::Value, sensitive: &[&str]) -> Vec<String> {
    let mut values = Vec::new();
    for name in sensitive {
        if let Some(value) = params.get(*name) {
            collect_sensitive_leaves(value, &mut values);
        }
    }
    values
}

/// Whether a value is too short to replace without mangling ordinary prose.
fn is_unredactable(value: &str) -> bool {
    !value.is_empty() && value.len() < 4
}

/// The forms a sensitive value can take in display text.
///
/// Tool results are JSON-serialized before display, so a value containing a
/// quote, backslash or control character appears escaped. Replacing only the
/// raw value would leave that serialized form visible, so both the raw value
/// and its JSON-escaped body are redacted.
fn redaction_forms(value: &str) -> Vec<String> {
    let mut forms = vec![value.to_string()];
    let Ok(serialized) = serde_json::to_string(value) else {
        return forms;
    };
    let Some(body) = serialized
        .strip_prefix('"')
        .and_then(|serialized| serialized.strip_suffix('"'))
    else {
        return forms;
    };
    if body != value {
        forms.push(body.to_string());
    }
    forms
}

/// Replace every non-empty form of a sensitive value with a redaction marker.
///
/// Matches are found against the original text and overlapping ranges are
/// replaced as one, so values that overlap cannot leave a remainder that a
/// later replacement no longer matches.
fn redact_values(text: &str, values: &[String]) -> String {
    let forms: Vec<String> = values
        .iter()
        .flat_map(|value| redaction_forms(value))
        .filter(|form| !form.is_empty())
        .collect();
    redact_ranges(text, &merge_ranges(match_ranges(text, &forms)))
}

/// Every occurrence of every form, as byte ranges of the original text.
///
/// Occurrences may overlap; advancing by one character after each match finds
/// all of them, including one starting inside the previous match.
fn match_ranges(text: &str, forms: &[String]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    for form in forms {
        let mut start = 0;
        while let Some(found) = text[start..].find(form.as_str()) {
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

/// Collect the scalar leaves of one sensitive parameter.
fn collect_sensitive_leaves(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(text) => out.push(text.clone()),
        serde_json::Value::Array(items) => {
            items
                .iter()
                .for_each(|item| collect_sensitive_leaves(item, out));
        }
        serde_json::Value::Object(map) => {
            map.values()
                .for_each(|item| collect_sensitive_leaves(item, out));
        }
        serde_json::Value::Number(number) => out.push(number.to_string()),
        serde_json::Value::Bool(flag) => out.push(flag.to_string()),
        serde_json::Value::Null => {}
    }
}
