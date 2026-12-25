//! What a run's events look like on their way to the log. Text is merged so a fast
//! engine does not cost a transaction per word, and tool traffic is bounded so one
//! large file or a long build cannot fill the log. Full tool items stay in
//! `thread_items` for the inspector.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};
use tokio::time::Instant;

/// Merged text waits this long at most before flushing to the store and SSE stream,
/// keeping live streaming smooth while avoiding per-token SQLite rewrites.
pub const FLUSH_AFTER: Duration = Duration::from_millis(60);
/// Maximum bytes buffered for one message delta before flushing early.
const FLUSH_BYTES: usize = 8 * 1024;
/// Maximum consecutive text/reasoning deltas coalesced before forcing a flush.
pub(crate) const FLUSH_DELTAS: usize = 64;
/// A tool's arguments in the log. Past this the JSON cannot be parsed, so this is set
/// above the usual call and not at a tidy preview size.
const MAX_ARGS_BYTES: usize = 16 * 1024;
const MAX_OUTPUT_BYTES: usize = 8 * 1024;
/// Tools in one run that keep their output in the log.
const MAX_SNAPSHOTS: usize = 64;
/// Maximum bytes kept for an error summary on a tool past `MAX_SNAPSHOTS`.
const MAX_DROPPED_ERROR_BYTES: usize = 1024;
/// Maximum compact file metadata entries kept per tool past `MAX_SNAPSHOTS`.
const MAX_DROPPED_FILES: usize = 32;
/// Maximum bytes kept for any single string field inside compact file metadata.
const MAX_FILE_FIELD_BYTES: usize = 512;
const CUT_NOTICE: &str = "\n[cut off here; the full output is in the raw item]";
const DROPPED_NOTICE: &str = "[output not kept: this run has had many tools]";

/// The longest prefix of `text` within `max` bytes, on a character boundary.
fn prefix(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

enum Pending {
    Text { id: String, text: String },
    Reasoning { id: String, text: String },
}

#[derive(Default)]
pub struct EventShaper {
    pending: Option<Pending>,
    due: Option<Instant>,
    deltas: usize,
    args: HashMap<String, usize>,
    output: HashMap<String, usize>,
    snapshots: HashSet<String>,
    failed_tools: HashSet<String>,
    exit_codes: HashMap<String, i64>,
    /// Keeps a reply's text back until it ends, for the `turn` streaming setting.
    whole_messages: bool,
}

impl EventShaper {
    pub fn new(whole_messages: bool) -> Self {
        Self {
            whole_messages,
            ..Self::default()
        }
    }

    /// When the merged text has to go out, if any is waiting.
    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// Everything waiting, in order. Called ahead of anything that isn't text.
    pub fn flush(&mut self) -> Vec<AgUiEvent> {
        self.due = None;
        self.deltas = 0;
        match self.pending.take() {
            Some(Pending::Text { id, text }) => vec![AgUiEvent::TextMessageContent {
                message_id: id,
                delta: text,
            }],
            Some(Pending::Reasoning { id, text }) => vec![AgUiEvent::ReasoningMessageContent {
                message_id: id,
                delta: text,
            }],
            None => Vec::new(),
        }
    }

    fn merge(&mut self, id: String, delta: String, reasoning: bool) -> Vec<AgUiEvent> {
        let same = match &mut self.pending {
            Some(Pending::Text { id: open, text }) if !reasoning && *open == id => Some(text),
            Some(Pending::Reasoning { id: open, text }) if reasoning && *open == id => Some(text),
            _ => None,
        };
        let mut ready = Vec::new();
        match same {
            Some(text) => {
                text.push_str(&delta);
                self.deltas += 1;
            }
            None => {
                ready = self.flush();
                self.deltas = 1;
                self.due =
                    (reasoning || !self.whole_messages).then(|| Instant::now() + FLUSH_AFTER);
                self.pending = Some(if reasoning {
                    Pending::Reasoning { id, text: delta }
                } else {
                    Pending::Text { id, text: delta }
                });
            }
        }
        if (reasoning || !self.whole_messages)
            && (self.deltas >= FLUSH_DELTAS
                || matches!(&self.pending, Some(Pending::Text { text, .. } | Pending::Reasoning { text, .. }) if text.len() >= FLUSH_BYTES))
        {
            ready.extend(self.flush());
        }
        ready
    }

    /// Takes one event and returns what can be written now, in order.
    pub fn push(&mut self, event: AgUiEvent) -> Vec<AgUiEvent> {
        match event {
            AgUiEvent::TextMessageContent { message_id, delta } => {
                self.merge(message_id, delta, false)
            }
            AgUiEvent::ReasoningMessageContent { message_id, delta } => {
                self.merge(message_id, delta, true)
            }
            other => {
                let mut ready = self.flush();
                ready.extend(self.bound(other));
                ready
            }
        }
    }

    fn may_keep(&mut self, tool: &str) -> bool {
        if self.snapshots.contains(tool) {
            return true;
        }
        if self.snapshots.len() >= MAX_SNAPSHOTS {
            return false;
        }
        self.snapshots.insert(tool.to_owned());
        true
    }

    fn bound(&mut self, event: AgUiEvent) -> Option<AgUiEvent> {
        match event {
            AgUiEvent::ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                let used = self.args.entry(tool_call_id.clone()).or_default();
                let room = MAX_ARGS_BYTES.saturating_sub(*used);
                let kept = prefix(&delta, room);
                if kept.is_empty() && !delta.is_empty() {
                    return None;
                }
                *used += kept.len();
                Some(AgUiEvent::ToolCallArgs {
                    delta: kept.to_owned(),
                    tool_call_id,
                })
            }
            AgUiEvent::ToolCallResult {
                message_id,
                tool_call_id,
                content,
                role,
            } => {
                let content = if !self.may_keep(&tool_call_id) {
                    let failed = self.failed_tools.contains(&tool_call_id);
                    let exit_code = self.exit_codes.get(&tool_call_id).copied();
                    compact_dropped_result(&content, failed, exit_code)
                } else if content.len() > MAX_OUTPUT_BYTES {
                    format!("{}{CUT_NOTICE}", prefix(&content, MAX_OUTPUT_BYTES))
                } else {
                    content
                };
                Some(AgUiEvent::ToolCallResult {
                    message_id,
                    tool_call_id,
                    content,
                    role,
                })
            }
            AgUiEvent::Custom { name, value } if name == "tool.output" => self
                .bound_output(value)
                .map(|value| AgUiEvent::Custom { name, value }),
            AgUiEvent::Custom { name, value } if name == "tool.outcome" => {
                if value.get("outcome").and_then(Value::as_str) == Some("failure")
                    && let Some(id) = value.get("toolCallId").and_then(Value::as_str)
                {
                    self.failed_tools.insert(id.to_owned());
                }
                Some(AgUiEvent::Custom { name, value })
            }
            AgUiEvent::Custom { name, value } if name == "tool.finished" => {
                if let (Some(id), Some(code)) = (
                    value.get("toolCallId").and_then(Value::as_str),
                    value.get("exitCode").and_then(Value::as_i64),
                ) {
                    self.exit_codes.insert(id.to_owned(), code);
                    if code != 0 {
                        self.failed_tools.insert(id.to_owned());
                    }
                }
                Some(AgUiEvent::Custom { name, value })
            }
            other => Some(other),
        }
    }

    /// Live output counts against the same limit per tool, and ends with one notice.
    fn bound_output(&mut self, value: Value) -> Option<Value> {
        let tool = value.get("toolCallId").and_then(Value::as_str)?.to_owned();
        let delta = value.get("delta").and_then(Value::as_str).unwrap_or("");
        if !self.may_keep(&tool) {
            return None;
        }
        let used = self.output.entry(tool.clone()).or_default();
        if *used >= MAX_OUTPUT_BYTES {
            return None;
        }
        let kept = prefix(delta, MAX_OUTPUT_BYTES - *used);
        let cut = kept.len() < delta.len();
        *used += if cut { MAX_OUTPUT_BYTES } else { kept.len() };
        let shown = if cut {
            format!("{kept}{CUT_NOTICE}")
        } else {
            kept.to_owned()
        };
        Some(json!({ "toolCallId": tool, "delta": shown }))
    }
}

fn bounded_text(text: &str, max: usize) -> String {
    if text.len() <= max {
        text.to_owned()
    } else {
        format!("{}{CUT_NOTICE}", prefix(text, max))
    }
}

/// Extracts only lightweight path/status/line-count metadata from one file entry,
/// discarding bulky diffs and file contents.
fn compact_file_entry(entry: &Value) -> Option<Value> {
    let obj = entry.as_object()?;
    let mut out = serde_json::Map::new();
    let mut has_path = false;
    for key in [
        "filePath",
        "relativePath",
        "path",
        "movePath",
        "type",
        "status",
    ] {
        if let Some(value) = obj.get(key).and_then(Value::as_str) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                if matches!(key, "filePath" | "relativePath" | "path") {
                    has_path = true;
                }
                out.insert(key.to_owned(), json!(prefix(trimmed, MAX_FILE_FIELD_BYTES)));
            }
        }
    }
    if !has_path {
        return None;
    }
    for key in ["additions", "deletions"] {
        if let Some(count) = obj.get(key).and_then(Value::as_u64) {
            out.insert(key.to_owned(), json!(count));
        }
    }
    Some(Value::Object(out))
}

fn compact_files_array(value: &Value) -> Option<Vec<Value>> {
    let entries: Vec<Value> = value
        .as_array()?
        .iter()
        .filter_map(compact_file_entry)
        .take(MAX_DROPPED_FILES)
        .collect();
    (!entries.is_empty()).then_some(entries)
}

fn extract_json_error(map: &serde_json::Map<String, Value>) -> Option<String> {
    if let Some(err) = map.get("error") {
        if let Some(text) = err.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            return Some(bounded_text(text, MAX_DROPPED_ERROR_BYTES));
        }
        if let Some(obj) = err.as_object()
            && let Some(text) = obj
                .get("message")
                .or_else(|| obj.get("error"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            return Some(bounded_text(text, MAX_DROPPED_ERROR_BYTES));
        }
    }
    map.get("errorMessage")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|text| bounded_text(text, MAX_DROPPED_ERROR_BYTES))
}

/// Past `MAX_SNAPSHOTS`, drops bulky stdout/file payloads while keeping lightweight structured
/// metadata (`metadata.files` path and +/- counts, non-zero exit codes, and bounded error text
/// on failed calls) so late-run edits and failures remain intelligible.
fn compact_dropped_result(content: &str, failed: bool, exit_code: Option<i64>) -> String {
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(content) {
        let meta_files = map
            .get("metadata")
            .and_then(|m| m.get("files"))
            .and_then(compact_files_array);
        let meta_filediff = map
            .get("metadata")
            .and_then(|m| m.get("filediff"))
            .and_then(compact_file_entry);
        let top_files = if meta_files.is_none() {
            map.get("files").and_then(compact_files_array)
        } else {
            None
        };
        let effective_exit = map
            .get("exitCode")
            .or_else(|| map.get("exit_code"))
            .and_then(Value::as_i64)
            .or(exit_code);
        let explicit_error = extract_json_error(&map);
        let json_failed = failed
            || effective_exit.is_some_and(|code| code != 0)
            || explicit_error.is_some()
            || map.get("isError").and_then(Value::as_bool) == Some(true)
            || matches!(
                map.get("status").and_then(Value::as_str),
                Some("error" | "failed")
            );
        let error_text = explicit_error.or_else(|| {
            if !json_failed {
                return None;
            }
            for key in ["stderr", "message", "output"] {
                if let Some(text) = map
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    return Some(bounded_text(text, MAX_DROPPED_ERROR_BYTES));
                }
            }
            None
        });
        let has_files = meta_files.is_some() || meta_filediff.is_some() || top_files.is_some();
        let has_nonzero_exit = effective_exit.is_some_and(|code| code != 0);
        if has_files || error_text.is_some() || has_nonzero_exit {
            let mut out = serde_json::Map::new();
            out.insert("output".into(), json!(DROPPED_NOTICE));
            if meta_files.is_some() || meta_filediff.is_some() {
                let mut meta = serde_json::Map::new();
                if let Some(files) = meta_files {
                    meta.insert("files".into(), Value::Array(files));
                }
                if let Some(diff) = meta_filediff {
                    meta.insert("filediff".into(), diff);
                }
                out.insert("metadata".into(), Value::Object(meta));
            }
            if let Some(files) = top_files {
                out.insert("files".into(), Value::Array(files));
            }
            if let Some(code) = effective_exit {
                out.insert("exitCode".into(), json!(code));
            }
            if let Some(err) = error_text {
                out.insert("error".into(), json!(err));
            }
            return Value::Object(out).to_string();
        }
        return DROPPED_NOTICE.to_owned();
    }

    let trimmed = content.trim();
    if (failed || trimmed.starts_with("<tool_use_error>")) && !trimmed.is_empty() {
        return bounded_text(trimmed, MAX_DROPPED_ERROR_BYTES);
    }
    DROPPED_NOTICE.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: &str, delta: &str) -> AgUiEvent {
        AgUiEvent::TextMessageContent {
            message_id: id.into(),
            delta: delta.into(),
        }
    }

    #[test]
    fn whole_messages_keep_text_until_the_message_ends() {
        let mut shaper = EventShaper::new(true);
        assert!(shaper.push(text("m", "one ")).is_empty());
        assert_eq!(shaper.due(), None);
        assert!(shaper.push(text("m", "two")).is_empty());
        let out = shaper.push(AgUiEvent::TextMessageEnd {
            message_id: "m".into(),
        });
        assert_eq!(out.len(), 2);
        assert!(
            matches!(&out[0], AgUiEvent::TextMessageContent { delta, .. } if delta == "one two")
        );
    }

    #[tokio::test]
    async fn deltas_merge_and_order_survives_anything_else() {
        let mut shaper = EventShaper::default();
        assert!(shaper.push(text("m", "a")).is_empty());
        assert!(shaper.push(text("m", "b")).is_empty());
        assert!(shaper.due().is_some());
        let ready = shaper.push(AgUiEvent::TextMessageEnd {
            message_id: "m".into(),
        });
        assert_eq!(ready.len(), 2);
        assert_eq!(ready[0], text("m", "ab"), "the text goes before its end");
        assert!(shaper.due().is_none());
    }

    #[tokio::test]
    async fn another_message_flushes_the_first_and_text_never_mixes_with_reasoning() {
        let mut shaper = EventShaper::default();
        shaper.push(text("one", "a"));
        assert_eq!(shaper.push(text("two", "b")), vec![text("one", "a")]);
        let ready = shaper.push(AgUiEvent::ReasoningMessageContent {
            message_id: "two".into(),
            delta: "c".into(),
        });
        assert_eq!(ready, vec![text("two", "b")]);
    }

    #[tokio::test]
    async fn a_large_buffer_goes_at_once_and_no_text_is_lost() {
        let mut shaper = EventShaper::default();
        let ready = shaper.push(text("m", &"x".repeat(FLUSH_BYTES)));
        assert_eq!(ready.len(), 1);
        assert!(shaper.flush().is_empty());
    }

    #[test]
    fn output_is_cut_on_a_character_boundary_and_says_so() {
        let mut shaper = EventShaper::default();
        let long = "é".repeat(MAX_OUTPUT_BYTES);
        let shaped = shaper.bound(AgUiEvent::ToolCallResult {
            message_id: "m".into(),
            tool_call_id: "t".into(),
            content: long,
            role: None,
        });
        let Some(AgUiEvent::ToolCallResult { content, .. }) = shaped else {
            panic!("a result stays a result");
        };
        assert!(content.len() <= MAX_OUTPUT_BYTES + CUT_NOTICE.len());
        assert!(content.ends_with(CUT_NOTICE));
    }

    #[test]
    fn arguments_stop_at_the_limit() {
        let mut shaper = EventShaper::default();
        let delta = |size: usize| AgUiEvent::ToolCallArgs {
            tool_call_id: "t".into(),
            delta: "x".repeat(size),
        };
        let mut kept = 0;
        for _ in 0..3 {
            if let Some(AgUiEvent::ToolCallArgs { delta, .. }) =
                shaper.bound(delta(MAX_ARGS_BYTES / 2 + 1))
            {
                kept += delta.len();
            }
        }
        assert_eq!(kept, MAX_ARGS_BYTES);
    }

    #[test]
    fn live_output_stops_once_with_a_notice() {
        let mut shaper = EventShaper::default();
        let chunk = || json!({ "toolCallId": "t", "delta": "x".repeat(MAX_OUTPUT_BYTES / 2 + 1) });
        assert!(shaper.bound_output(chunk()).is_some());
        let last = shaper.bound_output(chunk()).unwrap();
        assert!(last["delta"].as_str().unwrap().ends_with(CUT_NOTICE));
        assert_eq!(shaper.bound_output(chunk()), None);
    }

    #[test]
    fn past_the_snapshot_limit_a_tool_keeps_its_row_and_not_its_output() {
        let mut shaper = EventShaper::default();
        let result = |id: String| AgUiEvent::ToolCallResult {
            message_id: "m".into(),
            tool_call_id: id,
            content: "output".into(),
            role: None,
        };
        for index in 0..MAX_SNAPSHOTS {
            shaper.bound(result(index.to_string()));
        }
        let Some(AgUiEvent::ToolCallResult { content, .. }) = shaper.bound(result("late".into()))
        else {
            panic!("a result stays a result");
        };
        assert_eq!(content, DROPPED_NOTICE);
        let early = shaper.bound(result("3".into()));
        assert!(matches!(
            early,
            Some(AgUiEvent::ToolCallResult { content, .. }) if content == "output"
        ));
    }

    #[test]
    fn past_the_snapshot_limit_preserves_compact_file_metadata_and_drops_bulky_payloads() {
        let mut shaper = EventShaper::default();
        for index in 0..MAX_SNAPSHOTS {
            shaper.bound(AgUiEvent::ToolCallResult {
                message_id: "m".into(),
                tool_call_id: index.to_string(),
                content: "ok".into(),
                role: None,
            });
        }
        let bulky = json!({
            "output": "x".repeat(20_000),
            "metadata": {
                "files": [
                    {
                        "filePath": "/repo/src/app.rs",
                        "relativePath": "src/app.rs",
                        "type": "update",
                        "additions": 12,
                        "deletions": 4,
                        "diff": "+".repeat(10_000),
                        "before": "old".repeat(5_000),
                        "after": "new".repeat(5_000)
                    }
                ],
                "hugeExtra": "y".repeat(10_000)
            }
        })
        .to_string();
        let Some(AgUiEvent::ToolCallResult { content, .. }) =
            shaper.bound(AgUiEvent::ToolCallResult {
                message_id: "m".into(),
                tool_call_id: "late-edit".into(),
                content: bulky,
                role: None,
            })
        else {
            panic!("expected ToolCallResult");
        };
        let parsed: Value = serde_json::from_str(&content).expect("compact JSON");
        assert_eq!(parsed["output"], DROPPED_NOTICE);
        assert_eq!(parsed["metadata"]["files"].as_array().unwrap().len(), 1);
        let file = &parsed["metadata"]["files"][0];
        assert_eq!(file["relativePath"], "src/app.rs");
        assert_eq!(file["additions"], 12);
        assert_eq!(file["deletions"], 4);
        assert!(file.get("diff").is_none());
        assert!(file.get("before").is_none());
        assert!(parsed["metadata"].get("hugeExtra").is_none());
        assert!(
            content.len() < 512,
            "compact summary must stay bounded: {content}"
        );
    }

    #[test]
    fn past_the_snapshot_limit_preserves_bounded_error_summaries_on_failed_tools() {
        let mut shaper = EventShaper::default();
        for index in 0..MAX_SNAPSHOTS {
            shaper.bound(AgUiEvent::ToolCallResult {
                message_id: "m".into(),
                tool_call_id: index.to_string(),
                content: "ok".into(),
                role: None,
            });
        }
        // Failed via tool.outcome before ToolCallResult (ACP / Codex / Cursor order).
        shaper.bound(AgUiEvent::Custom {
            name: "tool.outcome".into(),
            value: json!({ "toolCallId": "late-fail", "outcome": "failure" }),
        });
        let Some(AgUiEvent::ToolCallResult { content, .. }) =
            shaper.bound(AgUiEvent::ToolCallResult {
                message_id: "m".into(),
                tool_call_id: "late-fail".into(),
                content: "error[E0308]: mismatched types".into(),
                role: None,
            })
        else {
            panic!("expected ToolCallResult");
        };
        assert_eq!(content, "error[E0308]: mismatched types");

        // Long error message is bounded cleanly on a char boundary.
        shaper.bound(AgUiEvent::Custom {
            name: "tool.finished".into(),
            value: json!({ "toolCallId": "late-long-fail", "exitCode": 101 }),
        });
        let Some(AgUiEvent::ToolCallResult { content, .. }) =
            shaper.bound(AgUiEvent::ToolCallResult {
                message_id: "m".into(),
                tool_call_id: "late-long-fail".into(),
                content: "é".repeat(MAX_DROPPED_ERROR_BYTES),
                role: None,
            })
        else {
            panic!("expected ToolCallResult");
        };
        assert!(content.len() <= MAX_DROPPED_ERROR_BYTES + CUT_NOTICE.len());
        assert!(content.ends_with(CUT_NOTICE));

        // Claude structural <tool_use_error> arrives before tool.outcome and is still preserved.
        let Some(AgUiEvent::ToolCallResult { content, .. }) =
            shaper.bound(AgUiEvent::ToolCallResult {
                message_id: "m".into(),
                tool_call_id: "late-claude-err".into(),
                content: "<tool_use_error>File does not exist.</tool_use_error>".into(),
                role: None,
            })
        else {
            panic!("expected ToolCallResult");
        };
        assert_eq!(
            content,
            "<tool_use_error>File does not exist.</tool_use_error>"
        );

        // JSON error with bulky body drops body but retains exitCode and error text.
        let Some(AgUiEvent::ToolCallResult { content, .. }) =
            shaper.bound(AgUiEvent::ToolCallResult {
                message_id: "m".into(),
                tool_call_id: "late-json-err".into(),
                content: json!({
                    "exitCode": 2,
                    "stdout": "z".repeat(10_000),
                    "error": { "message": "command exited with status 2" }
                })
                .to_string(),
                role: None,
            })
        else {
            panic!("expected ToolCallResult");
        };
        let parsed: Value = serde_json::from_str(&content).expect("compact JSON error");
        assert_eq!(parsed["exitCode"], 2);
        assert_eq!(parsed["error"], "command exited with status 2");
        assert_eq!(parsed["output"], DROPPED_NOTICE);
        assert!(parsed.get("stdout").is_none());

        // Non-error JSON with only bulky body drops to plain DROPPED_NOTICE.
        let Some(AgUiEvent::ToolCallResult { content, .. }) =
            shaper.bound(AgUiEvent::ToolCallResult {
                message_id: "m".into(),
                tool_call_id: "late-json-body".into(),
                content: json!({ "content": "a".repeat(10_000) }).to_string(),
                role: None,
            })
        else {
            panic!("expected ToolCallResult");
        };
        assert_eq!(content, DROPPED_NOTICE);
    }
}
