use crate::error::{CoreError, Result};

/// The most a title may hold, in characters (docs/issues.md, "Create, comment, react").
const MAX_TITLE_CHARS: usize = 256;
/// The most an issue body or a comment may hold, in bytes.
pub(in crate::issues) const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_LABELS: usize = 50;
/// The most a label name may hold, in characters. A label travels by name, so this is also the ceiling the picker keeps
/// a label name to (`web/src/features/issues/edit.ts`, `LABEL_NAME_MAX`): cutting below it would send a different label.
pub(in crate::issues) const MAX_LABEL_CHARS: usize = 200;
const MAX_ASSIGNEES: usize = 25;
/// The most a candidate id or a comment id may hold, in characters (a reader's own id cap).
const MAX_ID_CHARS: usize = 200;

/// An issue title as the contract takes it: one line, 1 to 256 characters, trimmed.
pub(in crate::issues) fn checked_title(input: &str) -> Result<String> {
    let title = input.trim();
    if title.is_empty() {
        return Err(CoreError::Invalid("The issue needs a title.".into()));
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(CoreError::Invalid(
            "The title is over 256 characters.".into(),
        ));
    }
    if title.chars().any(char::is_control) {
        return Err(CoreError::Invalid("A title is one line.".into()));
    }
    Ok(title.to_owned())
}

/// An issue body or a comment as the contract takes it: at most 64 KiB of bytes.
pub(in crate::issues) fn checked_body(input: &str, what: &str) -> Result<()> {
    if input.len() > MAX_BODY_BYTES {
        return Err(CoreError::Invalid(format!("{what} is over 64 KiB.")));
    }
    Ok(())
}

/// A comment is 1 to 64 KiB and not blank: the tracker's own text, sent as a field value.
pub(in crate::issues) fn checked_comment(input: &str) -> Result<&str> {
    checked_body(input, "The comment")?;
    if input.trim().is_empty() {
        return Err(CoreError::Invalid("The comment is empty.".into()));
    }
    Ok(input)
}

/// Label names, at most 50: each 1 to 200 characters and no control characters.
pub(in crate::issues) fn checked_labels(labels: &[String]) -> Result<()> {
    if labels.len() > MAX_LABELS {
        return Err(CoreError::Invalid("You can set at most 50 labels.".into()));
    }
    if labels.iter().any(|label| {
        label.is_empty()
            || label.chars().count() > MAX_LABEL_CHARS
            || label.chars().any(char::is_control)
    }) {
        return Err(CoreError::Invalid(
            "A label name is empty, too long or has control characters.".into(),
        ));
    }
    Ok(())
}

/// Candidate ids, at most 25: each 1 to 200 characters and no control characters. An id is how the tracker
/// addresses a person on a write, and the tracker refuses one it does not know.
pub(in crate::issues) fn checked_assignees(assignees: &[String]) -> Result<()> {
    if assignees.len() > MAX_ASSIGNEES {
        return Err(CoreError::Invalid(
            "You can assign at most 25 people.".into(),
        ));
    }
    for assignee in assignees {
        checked_id(assignee, "assignee")?;
    }
    Ok(())
}

/// A tracker id the person sent: non-empty, at most 200 characters, no control characters. It is a value the tracker
/// refuses when it does not know it, never part of a path or an argument.
pub(in crate::issues) fn checked_id(id: &str, what: &str) -> Result<()> {
    if id.is_empty() || id.chars().count() > MAX_ID_CHARS || id.chars().any(char::is_control) {
        return Err(CoreError::Invalid(format!("That {what} id is not valid.")));
    }
    Ok(())
}

/// A state name the person picked: 1 to 200 characters, no control characters. Whether the issue offers it is
/// checked against the detail's own `states` before the tracker is sent anything.
pub(in crate::issues) fn checked_state(state: &str) -> Result<()> {
    let state = state.trim();
    if state.is_empty() {
        return Err(CoreError::Invalid("A state needs a name.".into()));
    }
    if state.chars().count() > MAX_LABEL_CHARS || state.chars().any(char::is_control) {
        return Err(CoreError::Invalid(
            "That state name is too long or has control characters.".into(),
        ));
    }
    Ok(())
}
