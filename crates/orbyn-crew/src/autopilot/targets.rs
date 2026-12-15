//! Pure validation helpers for blast-radius guard target entries.

use orbyn_util::error::{CoreError, Result};
use serde_json::json;

use crate::{find_secret, redact};

/// The longest pattern: a hostname's own limit.
pub const PATTERN_MAX: usize = 253;
/// The longest note, in characters.
pub const NOTE_MAX: usize = 200;
/// The longest command the test takes, in characters.
pub const TEST_COMMAND_MAX: usize = 2000;
/// The longest command the test shows back.
pub const SHOWN_MAX: usize = 400;

/// A pattern as it is stored: lowercase, one name or `*.suffix`, letters, digits, `.`, `_` and `-`. A URL, a user, a port, a path or
/// anything the secret scan objects to is refused, so no entry holds a credential.
pub fn pattern(text: &str) -> Result<String> {
    let text = text.trim().to_lowercase();
    if text.is_empty() || text.len() > PATTERN_MAX {
        return Err(CoreError::Invalid(format!(
            "a target is 1 to {PATTERN_MAX} characters"
        )));
    }
    if text.contains("://") || text.contains('@') || text.contains(':') || text.contains('/') {
        return Err(CoreError::Invalid(
            "a target is a bare name, not a URL, a user, a port or a path".into(),
        ));
    }
    let name = text.strip_prefix("*.").unwrap_or(&text);
    let clean = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..");
    if !clean {
        return Err(CoreError::Invalid(
            "a target is letters, digits, '.', '_' and '-', or '*.' and a name".into(),
        ));
    }
    if find_secret(&json!(text)).is_some() {
        return Err(CoreError::Invalid(
            "this looks like a secret; a target is a name".into(),
        ));
    }
    Ok(text)
}

/// A note as it is stored: 1 to [`NOTE_MAX`] characters, no control character, no secret. Empty is no note.
pub fn note(text: Option<&str>) -> Result<Option<String>> {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    if text.chars().count() > NOTE_MAX {
        return Err(CoreError::Invalid(format!(
            "a note is at most {NOTE_MAX} characters"
        )));
    }
    if text.chars().any(char::is_control) {
        return Err(CoreError::Invalid(
            "a note has a character that cannot be shown".into(),
        ));
    }
    if find_secret(&json!(text)).is_some() {
        return Err(CoreError::Invalid(
            "this note holds a secret; it was not saved".into(),
        ));
    }
    Ok(Some(redact(text)))
}
