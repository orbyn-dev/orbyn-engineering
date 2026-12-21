//! Formatting and normalization helpers for typed AG-UI historical item extraction.

use orbyn_contracts::{HistoricalItem, HistoricalItemKind, ThreadEvent};
use serde_json::Value;

/// Maximum number of trailing characters retained from command execution output.
pub const COMMAND_OUTPUT_TAIL_CHARS: usize = 2_000;

/// Returns the trailing `max_chars` characters of `text` on a UTF-8 char boundary,
/// plus whether any leading characters were trimmed.
pub(crate) fn tail_chars(text: &str, max_chars: usize) -> (&str, bool) {
    if max_chars == 0 {
        return ("", !text.is_empty());
    }
    let mut iter = text.char_indices().rev();
    if let Some((start_idx, _)) = iter.nth(max_chars - 1) {
        if start_idx == 0 {
            (text, false)
        } else {
            (&text[start_idx..], true)
        }
    } else {
        (text, false)
    }
}

pub(super) fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(super) fn is_file_change_tool(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "file_change"
            | "filechange"
            | "write"
            | "edit"
            | "multiedit"
            | "notebookedit"
            | "write_file"
            | "edit_file"
            | "patch"
            | "apply_patch"
            | "delete_file"
            | "create_file"
    )
}

pub(super) fn is_command_tool(name: &str, args: Option<&Value>) -> bool {
    if matches!(
        name.to_ascii_lowercase().as_str(),
        "command"
            | "bash"
            | "shell"
            | "run_command"
            | "commandexecution"
            | "command_execution"
            | "exec"
            | "terminal"
    ) {
        return true;
    }
    !is_file_change_tool(name)
        && args
            .and_then(|v| v.get("command").or_else(|| v.get("cmd")))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
}

pub(super) fn extract_paths(value: &Value) -> Vec<String> {
    let mut paths = Vec::new();
    if let Some(files) = value.get("files").and_then(Value::as_array) {
        for entry in files {
            if let Some(path) = non_empty_str(entry.get("path")) {
                let adds = entry.get("additions").and_then(Value::as_u64);
                let dels = entry.get("deletions").and_then(Value::as_u64);
                match (adds, dels) {
                    (Some(a), Some(d)) => paths.push(format!("{path} (+{a}/-{d})")),
                    _ => paths.push(path.to_owned()),
                }
            }
        }
    }
    if let Some(arr) = value.get("paths").and_then(Value::as_array) {
        for item in arr {
            if let Some(path) = non_empty_str(Some(item)) {
                paths.push(path.to_owned());
            }
        }
    }
    for key in [
        "file_path",
        "filePath",
        "notebook_path",
        "path",
        "relative_path",
        "destination",
    ] {
        if let Some(path) = non_empty_str(value.get(key)) {
            let owned = path.to_owned();
            if !paths.contains(&owned) {
                paths.push(owned);
            }
        }
    }
    paths
}

pub(super) fn format_command_text(
    command: &str,
    status: Option<&str>,
    raw_output: &str,
    already_truncated: bool,
) -> (String, bool) {
    let (tail, tail_trimmed) = tail_chars(raw_output, COMMAND_OUTPUT_TAIL_CHARS);
    let truncated = already_truncated || tail_trimmed;
    let mut text = match status {
        Some(st) if !st.is_empty() => format!("$ {command} [{st}]"),
        _ => format!("$ {command}"),
    };
    if !tail.is_empty() {
        text.push('\n');
        text.push_str(tail);
    }
    (text, truncated)
}

pub(super) fn format_status(outcome: Option<&str>, exit_code: Option<i64>) -> Option<String> {
    match (outcome, exit_code) {
        (Some(out), Some(code)) => Some(format!("{out} (exit {code})")),
        (Some(out), None) => Some(out.to_owned()),
        (None, Some(code)) => Some(format!("exit {code}")),
        (None, None) => None,
    }
}

pub(super) fn format_plan_value(value: &Value) -> String {
    if let Some(s) = non_empty_str(Some(value)) {
        return s.to_owned();
    }
    for key in ["text", "plan", "summary", "content"] {
        if let Some(s) = non_empty_str(value.get(key)) {
            return s.to_owned();
        }
    }
    let steps = value
        .get("steps")
        .or_else(|| value.get("items"))
        .and_then(Value::as_array);
    let mut lines = Vec::new();
    if let Some(explanation) = non_empty_str(value.get("explanation")) {
        lines.push(explanation.to_owned());
    }
    if let Some(steps) = steps {
        for step in steps {
            let title =
                non_empty_str(step.get("title").or_else(|| step.get("step"))).unwrap_or("step");
            let status = non_empty_str(step.get("status")).unwrap_or("pending");
            lines.push(format!("- [{status}] {title}"));
        }
    }
    if lines.is_empty() {
        value.to_string()
    } else {
        lines.join("\n")
    }
}

pub(super) fn extract_pin_text(value: &Value) -> Option<String> {
    if let Some(s) = non_empty_str(Some(value)) {
        return Some(s.to_owned());
    }
    for key in [
        "text",
        "constraint",
        "rule",
        "content",
        "message",
        "summary",
    ] {
        if let Some(s) = non_empty_str(value.get(key)) {
            return Some(s.to_owned());
        }
    }
    (!value.is_null()).then(|| value.to_string())
}

pub(super) fn unwrap_proposed_plan(text: &str) -> String {
    let trimmed = text.trim();
    let inner = trimmed
        .strip_prefix("<proposed_plan>")
        .and_then(|rest| rest.strip_suffix("</proposed_plan>"))
        .unwrap_or(trimmed)
        .trim();
    inner.replace("<\\/proposed_plan>", "</proposed_plan>")
}

pub(super) fn item_from_event(
    thread_id: &str,
    event: &ThreadEvent,
    id: String,
    kind: HistoricalItemKind,
    text: String,
    status: Option<String>,
    truncated: bool,
) -> HistoricalItem {
    HistoricalItem {
        id,
        kind,
        role: None,
        thread_id: thread_id.to_owned(),
        run_id: event.run_id.clone(),
        seq: event.seq,
        ts: event.ts.clone(),
        text,
        status,
        truncated,
    }
}

pub(super) fn file_change_from_value(
    thread_id: &str,
    event: &ThreadEvent,
    value: &Value,
) -> Option<HistoricalItem> {
    let paths = extract_paths(value);
    if paths.is_empty() {
        return None;
    }
    let status = non_empty_str(value.get("status")).map(str::to_owned);
    let joined = paths.join(", ");
    let text = match status.as_deref() {
        Some(st) => format!("{joined} ({st})"),
        None => joined,
    };
    Some(item_from_event(
        thread_id,
        event,
        format!("file-{}", event.seq),
        HistoricalItemKind::FileChange,
        text,
        status,
        false,
    ))
}
