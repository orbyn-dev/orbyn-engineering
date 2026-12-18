//! Pi's own events to timeline events. The host passes each `pi --mode rpc` event through untouched
//! (only `agent_end` loses its message list), so this mapper reads the assistant message stream
//! (`message_update`: text and thinking), the tool executions and the run's token usage.

use std::collections::BTreeSet;

use orbyn_contracts::{AgUiEvent, ThreadUsage};
use serde_json::{Value, json};

use crate::agents::driver::EngineEvent;

const MAX_NOTIFY_MESSAGE_CHARS: usize = 500;
const MAX_NOTIFY_TITLE_CHARS: usize = 120;

/// What a Pi run sends, in order. A tool call id names one call, so a repeated start or end
/// cannot open or close it twice.
#[derive(Default)]
pub(crate) struct PiMapper {
    /// How many messages this run opened; every text and thinking block gets its own id.
    seq: u64,
    text: Option<String>,
    text_streamed: bool,
    reasoning: Option<String>,
    reasoning_streamed: bool,
    /// Open tool calls in start order, for a run that ends mid-tool.
    tools: Vec<String>,
    completed: BTreeSet<String>,
    result_usage: Option<Value>,
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn is_invisible_format(ch: char) -> bool {
    matches!(
        ch,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
    )
}

fn clean_notify_text(raw: &str, max_chars: usize) -> Option<String> {
    let stripped = crate::agents::attention::excerpt::plain(raw);
    let mut out = String::new();
    for word in stripped.split_whitespace() {
        let word: String = word
            .chars()
            .filter(|ch| !is_invisible_format(*ch))
            .collect();
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word);
    }
    if out.is_empty() {
        return None;
    }
    if let Some((cut, _)) = out.char_indices().nth(max_chars) {
        out.truncate(cut);
        if max_chars > 1
            && let Some((last_char, _)) = out.char_indices().last()
        {
            out.truncate(last_char);
            out.push('…');
        }
    }
    Some(out)
}

fn notify_level(update: &Value) -> Option<&'static str> {
    let raw = field(update, "notifyType").or_else(|| field(update, "level"))?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "info" => Some("info"),
        "warning" | "warn" => Some("warning"),
        "error" => Some("error"),
        _ => None,
    }
}

impl PiMapper {
    /// The host's `runDone.result.usage`: the run total, summed over its assistant messages.
    pub(crate) fn note_result_usage(&mut self, usage: Option<&Value>) {
        if let Some(usage) = usage {
            self.result_usage = Some(usage.clone());
        }
    }

    pub(crate) fn map(&mut self, update: &Value) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        match field(update, "type") {
            Some("message_update") => {
                if let Some(inner) = update.get("assistantMessageEvent") {
                    self.assistant(inner, &mut events);
                }
            }
            Some("tool_execution_start") => self.tool_start(update, &mut events),
            Some("tool_execution_end") => self.tool_end(update, &mut events),
            Some("extension_ui_request") => self.extension_ui(update, &mut events),
            Some("compaction_start") => self.compaction_start(update, &mut events),
            Some("compaction_end") => self.compaction_end(update, &mut events),
            Some("turn_end" | "agent_end") => self.close_turn(&mut events),
            _ => {}
        }
        events
    }

    /// What closes at the end of a run: open messages, every tool left open, then usage once. A tool
    /// the engine never answered is closed and nothing else is claimed, as the Claude and ACP mappers
    /// do: its row then reads `No result reported · ended without one` when the run ended normally
    /// and `Outcome unknown · run interrupted` when it was stopped (C4 rows, #1701).
    pub(crate) fn finish(&mut self) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        self.close_turn(&mut events);
        for call_id in std::mem::take(&mut self.tools) {
            self.completed.insert(call_id.clone());
            events.push(
                AgUiEvent::ToolCallEnd {
                    tool_call_id: call_id,
                }
                .into(),
            );
        }
        if let Some(usage) = self.result_usage.take() {
            let in_t = usage
                .get("inputTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let out_t = usage
                .get("outputTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let cache_read = usage
                .get("cacheRead")
                .or_else(|| usage.get("cachedInputTokens"))
                .or_else(|| usage.get("cacheReadTokens"))
                .and_then(Value::as_u64);
            let cache_write = usage
                .get("cacheWrite")
                .or_else(|| usage.get("cacheWriteTokens"))
                .or_else(|| usage.get("cacheCreationTokens"))
                .and_then(Value::as_u64);
            let reasoning = usage
                .get("reasoningTokens")
                .or_else(|| usage.get("reasoning"))
                .and_then(Value::as_u64);
            let total = usage
                .get("totalTokens")
                .or_else(|| usage.get("tokens"))
                .and_then(Value::as_u64)
                .unwrap_or_else(|| {
                    in_t.saturating_add(out_t)
                        .saturating_add(cache_read.unwrap_or(0))
                        .saturating_add(cache_write.unwrap_or(0))
                });
            let context_window = usage
                .get("contextWindow")
                .or_else(|| usage.get("context_window"))
                .and_then(Value::as_u64)
                .filter(|&w| w > 0);
            if total > 0 || context_window.is_some() {
                let mut raw = json!({
                    "inputTokens": in_t,
                    "outputTokens": out_t,
                    "tokens": total,
                });
                if let Some(obj) = raw.as_object_mut() {
                    if let Some(w) = context_window {
                        obj.insert("contextWindow".into(), json!(w));
                    }
                    if usage.get("compacted").and_then(Value::as_bool) == Some(true) {
                        obj.insert("compacted".into(), json!(true));
                    }
                    if let Some(read) = cache_read {
                        obj.insert("cacheRead".into(), json!(read));
                    }
                    if let Some(write) = cache_write {
                        obj.insert("cacheWrite".into(), json!(write));
                    }
                    if let Some(thought) = reasoning {
                        obj.insert("reasoningTokens".into(), json!(thought));
                    }
                    if let Some(cost) = usage.get("cost").filter(|v| !v.is_null()) {
                        obj.insert("cost".into(), cost.clone());
                    }
                }
                events.push(EngineEvent::Usage(ThreadUsage {
                    total_tokens: (total > 0).then_some(total),
                    context_window,
                    raw,
                }));
            }
        }
        events
    }

    fn assistant(&mut self, inner: &Value, events: &mut Vec<EngineEvent>) {
        let delta = field(inner, "delta").filter(|text| !text.is_empty());
        let content = field(inner, "content").filter(|text| !text.is_empty());
        match field(inner, "type") {
            Some("text_start") => {
                self.close_reasoning(events);
                self.open_text(events);
            }
            Some("text_delta") => {
                if let Some(delta) = delta {
                    self.close_reasoning(events);
                    self.text_content(delta, events);
                }
            }
            Some("text_end") => {
                if !self.text_streamed
                    && let Some(content) = content
                {
                    self.text_content(content, events);
                }
                self.close_text(events);
            }
            Some("thinking_start") => {
                self.close_text(events);
                self.open_reasoning(events);
            }
            Some("thinking_delta") => {
                if let Some(delta) = delta {
                    self.close_text(events);
                    self.reasoning_content(delta, events);
                }
            }
            Some("thinking_end") => {
                if !self.reasoning_streamed
                    && let Some(content) = content
                {
                    self.reasoning_content(content, events);
                }
                self.close_reasoning(events);
            }
            _ => {}
        }
    }

    fn tool_start(&mut self, update: &Value, events: &mut Vec<EngineEvent>) {
        let Some(call_id) = field(update, "toolCallId").filter(|id| !id.is_empty()) else {
            return;
        };
        self.close_turn(events);
        self.open_tool(call_id, update, events);
    }

    fn tool_end(&mut self, update: &Value, events: &mut Vec<EngineEvent>) {
        let Some(call_id) = field(update, "toolCallId").filter(|id| !id.is_empty()) else {
            return;
        };
        if self.completed.contains(call_id) {
            return;
        }
        self.close_turn(events);
        self.open_tool(call_id, update, events);
        self.completed.insert(call_id.to_owned());
        self.tools.retain(|open| open != call_id);
        events.push(
            AgUiEvent::ToolCallEnd {
                tool_call_id: call_id.to_owned(),
            }
            .into(),
        );
        let output: String = update
            .get("result")
            .and_then(|result| result.get("content"))
            .and_then(Value::as_array)
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(|part| field(part, "text"))
                    .collect()
            })
            .unwrap_or_default();
        events.push(
            AgUiEvent::ToolCallResult {
                message_id: format!("pi-tool-{call_id}"),
                tool_call_id: call_id.to_owned(),
                content: output,
                role: Some("tool".into()),
            }
            .into(),
        );
        if update.get("isError").and_then(Value::as_bool) == Some(true) {
            events.push(
                AgUiEvent::Custom {
                    name: "tool.outcome".into(),
                    value: json!({ "toolCallId": call_id, "outcome": "failure" }),
                }
                .into(),
            );
        }
    }

    fn open_tool(&mut self, call_id: &str, update: &Value, events: &mut Vec<EngineEvent>) {
        if self.completed.contains(call_id) || self.tools.iter().any(|open| open == call_id) {
            return;
        }
        self.tools.push(call_id.to_owned());
        events.push(
            AgUiEvent::ToolCallStart {
                tool_call_id: call_id.to_owned(),
                tool_call_name: field(update, "toolName").unwrap_or("tool").to_owned(),
            }
            .into(),
        );
        events.push(
            AgUiEvent::ToolCallArgs {
                tool_call_id: call_id.to_owned(),
                delta: update.get("args").map(Value::to_string).unwrap_or_default(),
            }
            .into(),
        );
    }

    fn open_text(&mut self, events: &mut Vec<EngineEvent>) -> String {
        if let Some(id) = &self.text {
            return id.clone();
        }
        self.seq += 1;
        let message_id = format!("pi-text-{}", self.seq);
        self.text = Some(message_id.clone());
        self.text_streamed = false;
        events.push(
            AgUiEvent::TextMessageStart {
                message_id: message_id.clone(),
                role: "assistant".into(),
            }
            .into(),
        );
        message_id
    }

    fn text_content(&mut self, text: &str, events: &mut Vec<EngineEvent>) {
        let message_id = self.open_text(events);
        self.text_streamed = true;
        events.push(
            AgUiEvent::TextMessageContent {
                message_id,
                delta: text.to_owned(),
            }
            .into(),
        );
    }

    fn close_text(&mut self, events: &mut Vec<EngineEvent>) {
        if let Some(message_id) = self.text.take() {
            events.push(AgUiEvent::TextMessageEnd { message_id }.into());
        }
    }

    fn open_reasoning(&mut self, events: &mut Vec<EngineEvent>) -> String {
        if let Some(id) = &self.reasoning {
            return id.clone();
        }
        self.seq += 1;
        let message_id = format!("pi-reasoning-{}", self.seq);
        self.reasoning = Some(message_id.clone());
        self.reasoning_streamed = false;
        events.push(
            AgUiEvent::ReasoningMessageStart {
                message_id: message_id.clone(),
                role: "reasoning".into(),
            }
            .into(),
        );
        message_id
    }

    fn reasoning_content(&mut self, text: &str, events: &mut Vec<EngineEvent>) {
        let message_id = self.open_reasoning(events);
        self.reasoning_streamed = true;
        events.push(
            AgUiEvent::ReasoningMessageContent {
                message_id,
                delta: text.to_owned(),
            }
            .into(),
        );
    }

    fn close_reasoning(&mut self, events: &mut Vec<EngineEvent>) {
        if let Some(message_id) = self.reasoning.take() {
            events.push(AgUiEvent::ReasoningMessageEnd { message_id }.into());
        }
    }

    fn close_turn(&mut self, events: &mut Vec<EngineEvent>) {
        self.close_text(events);
        self.close_reasoning(events);
    }

    fn extension_ui(&self, update: &Value, events: &mut Vec<EngineEvent>) {
        if field(update, "method") != Some("notify") {
            return;
        }
        let Some(message) = field(update, "message")
            .and_then(|raw| clean_notify_text(raw, MAX_NOTIFY_MESSAGE_CHARS))
        else {
            return;
        };
        let mut payload = serde_json::Map::new();
        payload.insert("message".into(), Value::String(message));
        if let Some(level) = notify_level(update) {
            payload.insert("level".into(), Value::String(level.to_owned()));
        }
        if let Some(title) =
            field(update, "title").and_then(|raw| clean_notify_text(raw, MAX_NOTIFY_TITLE_CHARS))
        {
            payload.insert("title".into(), Value::String(title));
        }
        events.push(
            AgUiEvent::Custom {
                name: "pi.notify".into(),
                value: Value::Object(payload),
            }
            .into(),
        );
    }

    fn compaction_start(&self, update: &Value, events: &mut Vec<EngineEvent>) {
        let trigger = field(update, "reason")
            .or_else(|| field(update, "trigger"))
            .unwrap_or("auto");
        events.push(
            AgUiEvent::Custom {
                name: "context.compacting".into(),
                value: json!({ "trigger": trigger }),
            }
            .into(),
        );
    }

    fn compaction_end(&self, update: &Value, events: &mut Vec<EngineEvent>) {
        let trigger = field(update, "reason")
            .or_else(|| field(update, "trigger"))
            .unwrap_or("auto");
        let aborted = update.get("aborted").and_then(Value::as_bool) == Some(true);
        let error_message = field(update, "errorMessage")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if aborted || error_message.is_some() {
            let message = error_message.unwrap_or(if aborted {
                "Context compaction was aborted."
            } else {
                "Context compaction failed."
            });
            events.push(
                AgUiEvent::Custom {
                    name: "context.compaction_failed".into(),
                    value: json!({
                        "trigger": trigger,
                        "cancelled": aborted,
                        "message": message,
                    }),
                }
                .into(),
            );
            return;
        }
        let result = update.get("result");
        let before_tokens = result
            .and_then(|r| r.get("tokensBefore"))
            .and_then(Value::as_u64);
        let after_tokens = result
            .and_then(|r| {
                r.get("estimatedTokensAfter")
                    .or_else(|| r.get("tokensAfter"))
            })
            .and_then(Value::as_u64);
        let summary = result
            .and_then(|r| field(r, "summary"))
            .or_else(|| field(update, "summary"))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut payload = serde_json::Map::new();
        payload.insert("trigger".into(), json!(trigger));
        if let Some(before) = before_tokens {
            payload.insert("beforeTokens".into(), json!(before));
        }
        if let Some(after) = after_tokens {
            payload.insert("afterTokens".into(), json!(after));
        }
        if let Some(summary) = summary {
            payload.insert("summary".into(), json!(summary));
        }
        // R2: the engine-host may derive the affected-history item count from Pi branch entries before
        // firstKeptEntryId. A committed Pi row always names the derivation source, even when no count
        // could be resolved; coveredItems is present only when the branch pinned that entry. Pi has no
        // covered-token field and none is mapped here.
        if let Some(covered) = result
            .and_then(|r| r.get("coveredItems"))
            .and_then(Value::as_u64)
        {
            payload.insert("coveredItems".into(), json!(covered));
        }
        if let Some(source) = result.and_then(|r| field(r, "coveredItemsSource")) {
            payload.insert("coveredItemsSource".into(), json!(source));
        }
        events.push(
            AgUiEvent::Custom {
                name: "context.compacted".into(),
                value: Value::Object(payload),
            }
            .into(),
        );
    }
}

#[cfg(test)]
#[path = "pi_delta_compaction_tests.rs"]
mod pi_delta_compaction_tests;

#[cfg(test)]
#[path = "pi_delta_tests.rs"]
mod tests;
