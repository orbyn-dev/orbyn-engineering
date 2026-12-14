use super::Redactor;
use orbyn_util::error::{CoreError, Result};

const LIST_CURSOR: &str = "v1:";
const OUTPUT_CURSOR: &str = "v1:";

pub(super) fn line_count(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    text.matches('\n').count() + usize::from(!text.ends_with('\n'))
}

/// The one place the rule set is applied to block text. The command and every
/// output page go through here; nothing else calls the Redactor for blocks.
pub(super) fn redact(redactor: &Redactor, text: &str) -> String {
    redactor.dotted(text)
}

/// Redacts `text` whole, cuts the result to `max_chars` characters, and counts
/// the values hidden at least partly inside the cut. A value wholly past the cut
/// is not counted; one the cut lands inside is, because its dots are partly kept.
pub(super) fn redacted_head(redactor: &Redactor, text: &str, max_chars: usize) -> (String, usize) {
    let stored: String = redact(redactor, text).chars().take(max_chars).collect();
    // Redaction swaps each hidden character for one bullet, so both strings have
    // the same character count; the cut's byte offset comes from the source text.
    let cut = text
        .char_indices()
        .nth(max_chars)
        .map_or(text.len(), |(at, _)| at);
    let hidden = redactor
        .span_ranges(text)
        .iter()
        .filter(|span| span.start < cut)
        .count();
    (stored, hidden)
}

pub(super) fn list_cursor(seq: u64) -> String {
    format!("{LIST_CURSOR}{seq}")
}

pub(super) fn parse_list_cursor(cursor: &str) -> Result<u64> {
    cursor
        .strip_prefix(LIST_CURSOR)
        .and_then(|rest| rest.parse::<u64>().ok())
        .ok_or_else(bad_cursor)
}

pub(super) fn output_cursor(block: &str, offset: usize) -> String {
    format!("{OUTPUT_CURSOR}{block}:{offset}")
}

pub(super) fn parse_output_cursor(cursor: &str, block: &str) -> Result<usize> {
    let rest = cursor.strip_prefix(OUTPUT_CURSOR).ok_or_else(bad_cursor)?;
    let (id, offset) = rest.rsplit_once(':').ok_or_else(bad_cursor)?;
    if id != block {
        return Err(bad_cursor());
    }
    offset.parse::<usize>().map_err(|_| bad_cursor())
}

pub(super) fn bad_cursor() -> CoreError {
    CoreError::Refused {
        status: 422,
        code: "bad_cursor",
        message: "That cursor is not one the service made.".into(),
        detail: serde_json::Value::Null,
    }
}

pub(super) fn cursor_expired() -> CoreError {
    CoreError::Refused {
        status: 410,
        code: "cursor_expired",
        message: "That cursor points at output the service dropped. Start again from the top."
            .into(),
        detail: serde_json::Value::Null,
    }
}
