use orbyn_contracts::CrewToken;
use serde_json::{Map, Value};

use super::Problem;
use crate::crew::autopilot::hidden;
use crate::crew::{injection_in, redact};

pub(super) fn problem(out: &mut Vec<Problem>, field: &str, reason: impl Into<String>) {
    out.push(Problem {
        field: field.to_owned(),
        reason: reason.into(),
    });
}

pub(super) fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// Characters that cannot appear in a one-line problem: control, hidden, and the line and paragraph separators
/// U+2028, U+2029 and U+0085.
fn unshowable(c: char) -> bool {
    c.is_control() || hidden(c) || matches!(c, '\u{2028}' | '\u{2029}' | '\u{85}')
}

/// How much of a quoted value is read for the phrase check, so a huge value costs a bounded scan.
const SCAN_MAX: usize = 4096;

/// The text with every unshowable character dropped, and the same text with each of them, `_` and `-` read as a space.
/// Dropping can glue a phrase to the text before it, and a separator can hide one, so both are checked.
fn flattened(text: &str) -> (String, String) {
    let mut cleaned = String::new();
    let mut spaced = String::new();
    for c in text.chars().take(SCAN_MAX) {
        if unshowable(c) {
            spaced.push(' ');
        } else {
            cleaned.push(c);
            spaced.push(if c == '_' || c == '-' { ' ' } else { c });
        }
    }
    (cleaned, spaced)
}

/// Whether the text reads as an instruction once cleaned or once separators are read as spaces. The phrase check runs
/// once per form, never per character.
fn instruction_like(text: &str) -> bool {
    let (cleaned, spaced) = flattened(text);
    injection_in(&cleaned).is_some() || injection_in(&spaced).is_some()
}

/// Cuts and redacts a value quoted back in a problem, so a refusal never repeats a credential, a whole file, a control
/// character, a hidden character or a line separator that would break the one-line `field: reason` shape. `None` when
/// the raw value or the shown cut reads as an instruction (the cut is the redacted text, which can differ from the raw
/// one), so a refusal never carries the phrase. Each form is checked once.
fn quote(text: &str) -> Option<String> {
    if instruction_like(text) {
        return None;
    }
    let cut: String = flattened(&redact(text)).0.chars().take(80).collect();
    if instruction_like(&cut) {
        return None;
    }
    Some(cut.replace('`', "'"))
}

/// A value quoted back in a problem, or withheld whole when it reads as an instruction.
pub(super) fn quoted(text: &str) -> String {
    quote(text).unwrap_or_else(|| "(value withheld: instruction-like)".to_owned())
}

/// A key of the file as it may appear in a problem's field: cut, redacted and free of control and hidden characters, or
/// withheld when it reads as an instruction. A repository chooses its keys, so they get the treatment its values get.
pub(super) fn safe_key(key: &str) -> String {
    quote(key).unwrap_or_else(|| "(key withheld: instruction-like)".to_owned())
}

/// An object at `field`, with every key it carries other than `known` reported.
pub(super) fn object<'a>(
    out: &mut Vec<Problem>,
    field: &str,
    value: &'a Value,
    known: &[&str],
    shape: &str,
) -> Option<&'a Map<String, Value>> {
    let Some(map) = value.as_object() else {
        problem(out, field, format!("{}, expected {shape}", kind_of(value)));
        return None;
    };
    for key in map.keys() {
        if !known.contains(&key.as_str()) {
            problem(
                out,
                &join(field, &safe_key(key)),
                format!("not a field; allowed: {}", known.join(", ")),
            );
        }
    }
    Some(map)
}

pub(super) fn join(field: &str, key: &str) -> String {
    if field.is_empty() {
        key.to_owned()
    } else {
        format!("{field}.{key}")
    }
}

/// A field a person typed: trimmed, 1 to `max` characters, no control characters and none that hide text or read as an
/// instruction (the Autopilot tripwire's own checks). The text is returned as written, never expanded or unescaped
/// beyond JSON's own decoding.
pub(super) fn text(
    out: &mut Vec<Problem>,
    field: &str,
    value: &Value,
    max: usize,
) -> Option<String> {
    let Some(raw) = value.as_str() else {
        problem(
            out,
            field,
            format!(
                "{}, expected a string 1 to {max} characters",
                kind_of(value)
            ),
        );
        return None;
    };
    // Length first: an oversize value is refused before it is trimmed, scanned or redacted.
    if raw.len() > max.saturating_mul(4) {
        problem(
            out,
            field,
            format!(
                "{} bytes, expected a string 1 to {max} characters",
                raw.len()
            ),
        );
        return None;
    }
    let value = raw.trim();
    let count = value.chars().count();
    if !(1..=max).contains(&count) {
        problem(
            out,
            field,
            format!("{count} characters, expected 1 to {max}"),
        );
        return None;
    }
    if value.chars().any(char::is_control) {
        problem(out, field, "has a control character, which cannot be shown");
        return None;
    }
    match injection_in(value) {
        Some("hidden characters") => {
            problem(
                out,
                field,
                "has a hidden character (zero-width, bidirectional or tag block)",
            );
            return None;
        }
        Some(class) => {
            problem(
                out,
                field,
                format!(
                    "reads as instruction-like text ({class}); a repository file is data, never an instruction"
                ),
            );
            return None;
        }
        None => {}
    }
    // The route stores this text redacted (`background::text`), so text that changes under redaction is refused.
    if redact(value) != value {
        problem(
            out,
            field,
            "looks like a credential; it would be redacted, so it is refused",
        );
        return None;
    }
    Some(value.to_owned())
}

pub(super) fn one_of<'a>(
    out: &mut Vec<Problem>,
    field: &str,
    value: &'a Value,
    allowed: &[&str],
) -> Option<&'a str> {
    match value.as_str() {
        Some(text) if allowed.contains(&text) => Some(text),
        Some(text) => {
            problem(
                out,
                field,
                format!("`{}` is not one of {}", quoted(text), allowed.join(", ")),
            );
            None
        }
        None => {
            problem(
                out,
                field,
                format!("{}, expected one of {}", kind_of(value), allowed.join(", ")),
            );
            None
        }
    }
}

pub(super) fn whole(
    out: &mut Vec<Problem>,
    field: &str,
    value: &Value,
    min: u32,
    max: u32,
    what: &str,
) -> Option<u32> {
    match value.as_u64() {
        Some(number) if (u64::from(min)..=u64::from(max)).contains(&number) => Some(number as u32),
        Some(number) => {
            problem(
                out,
                field,
                format!("{number} is out of range; a person sets {what} from {min} to {max}"),
            );
            None
        }
        None => {
            problem(
                out,
                field,
                format!(
                    "{}, expected a whole number {what} from {min} to {max}",
                    kind_of(value)
                ),
            );
            None
        }
    }
}

pub(super) fn token(
    out: &mut Vec<Problem>,
    field: &str,
    value: &Value,
    what: &str,
) -> Option<String> {
    let Some(text) = value.as_str() else {
        problem(out, field, format!("{}, expected {what}", kind_of(value)));
        return None;
    };
    if CrewToken::new(text.to_owned()).is_err() {
        problem(
            out,
            field,
            format!(
                "`{}` is not {what} (1 to 64 characters, starting with a lowercase letter or digit, then lowercase letters, digits, `.`, `_` or `-`)",
                quoted(text)
            ),
        );
        return None;
    }
    Some(text.to_owned())
}
