//! On-demand lookup and UTF-8-safe pagination for historical thread items.

use std::collections::{HashMap, HashSet};

use orbyn_contracts::{AgUiEvent, HistoricalItem, HistoricalItemKind, ThreadEvent};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::HANDOFF_BUDGET_CHARS;
use crate::Store;
use crate::error::Result;

pub const DEFAULT_MAX_CHARS_PER_ITEM: usize = 4_000;
pub const MIN_MAX_CHARS_PER_ITEM: usize = 1;
pub const MAX_MAX_CHARS_PER_ITEM: usize = 64_000;

/// One paginated slice of a historical thread item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadItemPage {
    pub item: HistoricalItem,
    pub text_chunk: String,
    pub text_offset: usize,
    pub total_chars: usize,
    pub next_text_offset: Option<usize>,
}

/// Summary transcript paired with omitted item IDs and an actionable recovery hint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSummaryOmissions {
    pub text: String,
    pub omitted_item_ids: Vec<String>,
    pub omitted_count: u64,
    pub recovery_hint: String,
}

/// Formats an actionable recovery hint telling callers how to inspect omitted items.
pub fn format_omitted_recovery_hint(
    thread_id: &str,
    omitted_item_ids: &[String],
    omitted_count: u64,
) -> String {
    if omitted_count == 0 && omitted_item_ids.is_empty() {
        return String::new();
    }
    let count = omitted_count.max(omitted_item_ids.len() as u64);
    let q = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""));
    let (tid, iid) = (
        q(thread_id),
        omitted_item_ids
            .first()
            .map_or_else(|| "\"<item_id>\"".into(), |id| q(id)),
    );
    let call = format!(
        "orbyn_thread_read({{ thread_id: {tid}, view: \"item\", item_id: {iid}, max_chars_per_item: {DEFAULT_MAX_CHARS_PER_ITEM} }})"
    );
    if omitted_item_ids.is_empty() {
        return format!(
            "Omitted {count} earlier item(s). Discover IDs with `orbyn_thread_read({{ thread_id: {tid}, view: \"activity\" }})` and fetch one with `{call}`."
        );
    }
    let head = omitted_item_ids
        .iter()
        .take(5)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let more = omitted_item_ids.len().saturating_sub(5);
    if more > 0 {
        format!("Omitted {count} earlier item(s) ({head}, +{more} more). Fetch with `{call}`.")
    } else {
        format!("Omitted {count} earlier item(s) ({head}). Fetch with `{call}`.")
    }
}

#[derive(Default)]
struct ToolAcc {
    name: String,
    args: String,
    output: String,
    result: Option<String>,
    exit_code: Option<i64>,
    outcome: Option<String>,
    ended: bool,
}

impl ToolAcc {
    fn format_text(&self) -> String {
        let mut out = if self.args.trim().is_empty() {
            self.name.clone()
        } else {
            format!("{} {}", self.name, self.args.trim())
        };
        if let Some(body) = self
            .result
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| (!self.output.is_empty()).then_some(self.output.as_str()))
        {
            out.push_str(&format!("\n{body}"));
        }
        if let Some(code) = self.exit_code {
            out.push_str(&format!("\nexit_code={code}"));
        }
        out
    }

    fn status(&self) -> String {
        self.outcome
            .clone()
            .unwrap_or_else(|| match self.exit_code {
                Some(0) => "success".into(),
                Some(_) => "failure".into(),
                None if self.result.is_some() || self.ended => "completed".into(),
                None => "running".into(),
            })
    }
}

fn message_kind(id: &str, role: &str, text: &str) -> HistoricalItemKind {
    use HistoricalItemKind::*;
    if id.starts_with("proposed-plan-")
        || (role != "user" && text.trim_start().starts_with("<proposed_plan>"))
    {
        ProposedPlan
    } else if role == "user" {
        UserMessage
    } else {
        AssistantMessage
    }
}

fn tool_kind(name: &str) -> HistoricalItemKind {
    let lower = name.trim().to_ascii_lowercase();
    let is_file = "|file_change|filechange|write|edit|multiedit|notebookedit|apply_patch|patch|create_file|edit_file|write_file|replace_file_content|multi_replace_file_content|"
        .contains(&format!("|{lower}|"))
        || lower.contains("file_change")
        || lower.contains("filechange");
    if is_file {
        HistoricalItemKind::FileChange
    } else {
        HistoricalItemKind::CommandExecution
    }
}

fn format_value(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
    }
}

fn format_plan_snapshot(content: &Value) -> String {
    let Some(steps) = content.get("steps").and_then(Value::as_array) else {
        return format_value(content);
    };
    let mut lines: Vec<String> = content
        .get("explanation")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .into_iter()
        .collect();
    for s in steps {
        lines.push(format!(
            "[{}] {}",
            s.get("status").and_then(Value::as_str).unwrap_or("pending"),
            s.get("title").and_then(Value::as_str).unwrap_or("")
        ));
    }
    if lines.is_empty() {
        format_value(content)
    } else {
        lines.join("\n")
    }
}

#[derive(Default)]
struct ItemBuilder {
    items: Vec<HistoricalItem>,
    msg_idx: HashMap<String, usize>,
    tool_idx: HashMap<String, (usize, ToolAcc)>,
}

impl ItemBuilder {
    fn push(
        &mut self,
        ev: &ThreadEvent,
        id: String,
        kind: HistoricalItemKind,
        role: Option<&str>,
    ) -> usize {
        let idx = self.items.len();
        self.items.push(HistoricalItem {
            id,
            kind,
            role: role.map(str::to_owned),
            thread_id: ev.thread_id.clone(),
            run_id: ev.run_id.clone(),
            seq: ev.seq,
            ts: ev.ts.clone(),
            text: String::new(),
            status: None,
            truncated: false,
        });
        idx
    }

    fn push_evt(&mut self, ev: &ThreadEvent, kind: HistoricalItemKind, text: String, st: &str) {
        let idx = self.push(ev, format!("evt:{}", ev.seq), kind, None);
        self.items[idx].text = text;
        self.items[idx].status = (!st.is_empty()).then(|| st.to_owned());
    }

    fn ensure_msg(&mut self, ev: &ThreadEvent, raw_id: &str, role: Option<&str>) -> usize {
        let id = if raw_id.is_empty() {
            format!("evt:{}", ev.seq)
        } else {
            raw_id.to_owned()
        };
        if let Some(&idx) = self.msg_idx.get(&id) {
            if self.items[idx].role.is_none() {
                self.items[idx].role = role.map(str::to_owned);
            }
            return idx;
        }
        let r = role.unwrap_or("assistant");
        let idx = self.push(ev, id.clone(), message_kind(&id, r, ""), Some(r));
        self.msg_idx.insert(id, idx);
        idx
    }

    fn ensure_tool(&mut self, ev: &ThreadEvent, id: &str, name: &str) -> (usize, &mut ToolAcc) {
        if !self.tool_idx.contains_key(id) {
            let idx = self.push(ev, format!("evt:{}", ev.seq), tool_kind(name), Some("tool"));
            self.items[idx].status = Some("running".into());
            let acc = ToolAcc {
                name: name.to_owned(),
                ..Default::default()
            };
            self.tool_idx.insert(id.to_owned(), (idx, acc));
        }
        let (idx, acc) = self.tool_idx.get_mut(id).expect("inserted above");
        (*idx, acc)
    }

    fn observe(&mut self, ev: &ThreadEvent) {
        use AgUiEvent::*;
        use HistoricalItemKind::*;
        match &ev.event {
            TextMessageStart { message_id, role } => {
                self.ensure_msg(ev, message_id, Some(role));
            }
            TextMessageContent { message_id, delta } => {
                let idx = self.ensure_msg(ev, message_id, None);
                self.items[idx].text.push_str(delta);
                let role = self.items[idx].role.as_deref().unwrap_or("assistant");
                self.items[idx].kind =
                    message_kind(&self.items[idx].id, role, &self.items[idx].text);
            }
            TextMessageEnd { message_id } => {
                if let Some(&idx) = self.msg_idx.get(message_id) {
                    self.items[idx].status = Some("completed".into());
                }
            }
            ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                self.ensure_tool(ev, tool_call_id, tool_call_name);
            }
            ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                if let Some((_, acc)) = self.tool_idx.get_mut(tool_call_id) {
                    acc.args.push_str(delta);
                }
            }
            ToolCallEnd { tool_call_id } => {
                if let Some((_, acc)) = self.tool_idx.get_mut(tool_call_id) {
                    acc.ended = true;
                }
            }
            ToolCallResult {
                tool_call_id,
                content,
                role,
                ..
            } => {
                let (idx, acc) = self.ensure_tool(ev, tool_call_id, "tool");
                acc.result = Some(content.clone());
                if let Some(r) = role {
                    self.items[idx].role = Some(r.clone());
                }
            }
            RunError { message, code } => {
                let text = code
                    .as_deref()
                    .filter(|c| !c.is_empty())
                    .map_or_else(|| message.clone(), |c| format!("[{c}] {message}"));
                self.push_evt(ev, Error, text, "failed");
            }
            RunFinished {
                outcome: Some(out), ..
            } if out.get("type").and_then(Value::as_str) == Some("interrupt") => {
                let text = out
                    .get("interrupts")
                    .map(format_value)
                    .unwrap_or_else(|| format_value(out));
                self.push_evt(ev, RunInterruptResult, text, "interrupted");
            }
            ActivitySnapshot {
                activity_type,
                content,
                ..
            } => match activity_type.as_str() {
                "plan" => self.push_evt(ev, ActivePlan, format_plan_snapshot(content), "active"),
                "diff" => self.push_evt(ev, FileChange, format_value(content), "completed"),
                _ => {}
            },
            Custom { name, value } => self.observe_custom(ev, name, value),
            _ => {}
        }
    }

    fn observe_custom(&mut self, ev: &ThreadEvent, name: &str, value: &Value) {
        use HistoricalItemKind::*;
        if let Some(id) = value.get("toolCallId").and_then(Value::as_str)
            && let Some((_, acc)) = self.tool_idx.get_mut(id)
        {
            match name {
                "tool.output" => {
                    acc.output
                        .push_str(value.get("delta").and_then(Value::as_str).unwrap_or(""));
                    return;
                }
                "tool.finished" => {
                    acc.exit_code = value.get("exitCode").and_then(Value::as_i64);
                    return;
                }
                "tool.outcome" => {
                    acc.outcome = value
                        .get("outcome")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    return;
                }
                _ => {}
            }
        }
        let mapped = match name {
            "steer.failed" | "context.compaction_failed" => Some((Error, "failed")),
            "goal.updated" => Some((
                ActivePlan,
                value.get("status").and_then(Value::as_str).unwrap_or(""),
            )),
            "pinned.constraint" => Some((PinnedConstraint, "")),
            "run.interrupt" | "thread.interrupt" => Some((RunInterruptResult, "interrupted")),
            _ => None,
        };
        if let Some((kind, st)) = mapped {
            self.push_evt(ev, kind, format_value(value), st);
        }
    }

    fn finish(mut self) -> Vec<HistoricalItem> {
        for (idx, acc) in self.tool_idx.into_values() {
            self.items[idx].text = acc.format_text();
            self.items[idx].status = Some(acc.status());
        }
        self.items
    }
}

fn slice_chars(text: &str, offset: usize, limit: usize) -> (String, usize, Option<usize>) {
    let (mut total, mut start, mut end) = (0usize, None, None);
    let end_char = offset.saturating_add(limit);
    for (idx, (byte_idx, _)) in text.char_indices().enumerate() {
        if idx == offset {
            start = Some(byte_idx);
        }
        if idx == end_char {
            end = Some(byte_idx);
        }
        total += 1;
    }
    let chunk = start.map_or_else(String::new, |s| {
        end.map_or_else(|| &text[s..], |e| &text[s..e]).to_owned()
    });
    (chunk, total, (end_char < total).then_some(end_char))
}

fn fallback_omitted_item_ids(items: &[HistoricalItem]) -> Vec<String> {
    let mut line_starts: HashMap<&str, usize> = HashMap::new();
    let (mut cursor, mut first) = (0usize, true);
    for item in items {
        if matches!(
            item.kind,
            HistoricalItemKind::UserMessage
                | HistoricalItemKind::AssistantMessage
                | HistoricalItemKind::ProposedPlan
        ) {
            if !first {
                cursor += 1;
            }
            first = false;
            line_starts.insert(item.id.as_str(), cursor);
            cursor +=
                item.role.as_deref().unwrap_or("").chars().count() + 2 + item.text.chars().count();
        }
    }
    let kept_start = cursor.saturating_sub(HANDOFF_BUDGET_CHARS);
    let mut seen = HashSet::new();
    items
        .iter()
        .filter(|i| {
            line_starts
                .get(i.id.as_str())
                .is_none_or(|&s| s < kept_start)
        })
        .filter(|i| seen.insert(i.id.clone()))
        .map(|i| i.id.clone())
        .collect()
}

impl Store {
    /// Extracts typed historical items from `effective_handoff_events` with stable IDs.
    pub fn list_thread_historical_items(&self, thread_id: &str) -> Result<Vec<HistoricalItem>> {
        let through = self.latest_seq(thread_id)?;
        let events = self.effective_handoff_events(thread_id, through, &[])?;
        let mut builder = ItemBuilder::default();
        for ev in &events {
            builder.observe(ev);
        }
        Ok(builder.finish())
    }

    /// Reads one historical item paginated by Unicode scalar (`char`) offset.
    pub fn read_thread_item_page(
        &self,
        thread_id: &str,
        item_id: &str,
        max_chars_per_item: usize,
        text_offset: usize,
    ) -> Result<Option<ThreadItemPage>> {
        let limit = max_chars_per_item.clamp(MIN_MAX_CHARS_PER_ITEM, MAX_MAX_CHARS_PER_ITEM);
        let Some(item) = self
            .list_thread_historical_items(thread_id)?
            .into_iter()
            .find(|i| i.id == item_id)
        else {
            return Ok(None);
        };
        let (text_chunk, total_chars, next_text_offset) =
            slice_chars(&item.text, text_offset, limit);
        Ok(Some(ThreadItemPage {
            item,
            text_chunk,
            text_offset,
            total_chars,
            next_text_offset,
        }))
    }

    /// Returns `recovery_handoff` paired with omitted item IDs, count, and recovery hint.
    pub fn thread_summary_with_omissions(&self, thread_id: &str) -> Result<ThreadSummaryOmissions> {
        let text = self.recovery_handoff(thread_id)?;
        let (omitted_item_ids, omitted_count) =
            if let Some(h) = self.latest_ready_context_handoff(thread_id)? {
                (h.omitted_item_ids, h.omitted_count)
            } else {
                let ids = fallback_omitted_item_ids(&self.list_thread_historical_items(thread_id)?);
                let count = ids.len() as u64;
                (ids, count)
            };
        let recovery_hint =
            format_omitted_recovery_hint(thread_id, &omitted_item_ids, omitted_count);
        Ok(ThreadSummaryOmissions {
            text,
            omitted_item_ids,
            omitted_count,
            recovery_hint,
        })
    }
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{AgUiEvent, ContextHandoff, HistoricalItemKind, RunState};
    use serde_json::json;

    use super::*;
    use crate::tests::{admit, fixture};

    fn run_ndjson(store: &Store, thread_id: &str, ndjson: &str) {
        let run = admit(store, thread_id).unwrap();
        store.mark_starting(&run.id).unwrap();
        store.mark_running(&run.id).unwrap();
        for line in ndjson.lines().map(str::trim).filter(|l| !l.is_empty()) {
            store
                .append_run_event(&run.id, &serde_json::from_str::<AgUiEvent>(line).unwrap())
                .unwrap();
        }
        store
            .finish_run(&run.id, RunState::Completed, None)
            .unwrap();
    }

    #[test]
    fn list_thread_historical_items_and_utf8_pagination_work_end_to_end() {
        let f = fixture();
        run_ndjson(
            &f.store,
            &f.thread,
            "{\"type\":\"TEXT_MESSAGE_START\",\"messageId\":\"m-old\",\"role\":\"user\"}\n{\"type\":\"TEXT_MESSAGE_CONTENT\",\"messageId\":\"m-old\",\"delta\":\"old\"}",
        );
        let clear = AgUiEvent::Custom {
            name: "thread.cleared".into(),
            value: json!({}),
        };
        f.store
            .commit(|tx, app| crate::insert_event(tx, app, &f.thread, None, &clear).map(|_| ()))
            .unwrap();
        let payload = "alpha-你好🚀世界-omega";
        let body = format!(
            r#"
            {{"type":"TEXT_MESSAGE_START","messageId":"m-user","role":"user"}}
            {{"type":"TEXT_MESSAGE_CONTENT","messageId":"m-user","delta":"{payload}"}}
            {{"type":"TEXT_MESSAGE_END","messageId":"m-user"}}
            {{"type":"TOOL_CALL_START","toolCallId":"tc-cmd","toolCallName":"command"}}
            {{"type":"CUSTOM","name":"tool.finished","value":{{"toolCallId":"tc-cmd","exitCode":0}}}}
            {{"type":"TOOL_CALL_RESULT","messageId":"tr-1","toolCallId":"tc-cmd","content":"README.md","role":"tool"}}
            {{"type":"TOOL_CALL_START","toolCallId":"tc-edit","toolCallName":"file_change"}}
            {{"type":"TOOL_CALL_RESULT","messageId":"tr-2","toolCallId":"tc-edit","content":"src/lib.rs","role":"tool"}}
            {{"type":"ACTIVITY_SNAPSHOT","messageId":"p-1","activityType":"plan","content":{{"explanation":"Ship","steps":[{{"title":"s1","status":"completed"}}]}},"replace":true}}
            {{"type":"RUN_ERROR","message":"disk full","code":"E_DISK"}}
            {{"type":"RUN_FINISHED","threadId":"{}","runId":"r","outcome":{{"type":"interrupt","interrupts":["approval"]}}}}
            {{"type":"TEXT_MESSAGE_START","messageId":"proposed-plan-1","role":"assistant"}}
            {{"type":"TEXT_MESSAGE_CONTENT","messageId":"proposed-plan-1","delta":"<proposed_plan>\n1\n</proposed_plan>"}}
        "#,
            f.thread
        );
        run_ndjson(&f.store, &f.thread, &body);

        let items = f.store.list_thread_historical_items(&f.thread).unwrap();
        assert!(items.iter().all(|item| item.id != "m-old"));
        let kinds: Vec<_> = items.iter().skip(1).map(|i| i.kind).collect();
        use HistoricalItemKind::*;
        assert!(
            matches!(
                kinds.as_slice(),
                [
                    UserMessage,
                    CommandExecution,
                    FileChange,
                    ActivePlan,
                    Error,
                    RunInterruptResult,
                    ProposedPlan
                ]
            ),
            "{kinds:?}"
        );
        assert!(items[2].id.starts_with("evt:") && items[2].status.as_deref() == Some("success"));
        assert_eq!(items[5].text, "[E_DISK] disk full");

        let p = |id, l, o| f.store.read_thread_item_page(&f.thread, id, l, o).unwrap();
        let page = |l, o| {
            let r = p("m-user", l, o).unwrap();
            (r.text_chunk, r.next_text_offset, r.total_chars)
        };
        let n = payload.chars().count();
        assert_eq!(page(8, 0), ("alpha-你好".into(), Some(8), n));
        assert_eq!(page(8, 8), ("🚀世界-omeg".into(), Some(16), n));
        assert_eq!(page(8, 16), ("a".into(), None, n));
        assert_eq!(page(0, 6), ("你".into(), Some(7), n));
        assert!(p("missing", 100, 0).is_none());
    }

    #[test]
    fn format_omitted_recovery_hint_matches_call_shape_and_summary_uses_handoff() {
        assert_eq!(format_omitted_recovery_hint("t-1", &[], 0), "");
        let hint = format_omitted_recovery_hint("t-1", &["evt:4".into(), "m-2".into()], 2);
        assert!(hint.contains(r#"orbyn_thread_read({ thread_id: "t-1", view: "item", item_id: "evt:4", max_chars_per_item: 4000 })"#), "{hint}");
        let f = fixture();
        let h: ContextHandoff = serde_json::from_value(json!({"id":"h-1","thread_id":f.thread,"strategy":"full_thread_summary","status":"ready","through_seq":1,"summary_text":"short","included_items":[],"omitted_item_ids":["evt:1"],"omitted_count":1,"estimated_tokens":10,"token_budget":4000,"created_at":"2026-12-21T00:00:00Z"})).unwrap();
        f.store.create_context_handoff(&h).unwrap();
        let s = f.store.thread_summary_with_omissions(&f.thread).unwrap();
        assert_eq!(s.omitted_item_ids, ["evt:1"]);
        assert_eq!(s.omitted_count, 1);
        assert!(s.recovery_hint.contains(r#"item_id: "evt:1""#));
    }
}
