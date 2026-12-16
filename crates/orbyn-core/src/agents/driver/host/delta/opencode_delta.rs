//! OpenCode's own event stream (`session.*`) as the engine host passes it through, mapped to
//! timeline events: assistant text and reasoning, tool calls and results, and the turn's token
//! usage. An assistant message is named by its message id and text ordinal, so a repeated start
//! or completion cannot open or close a message twice.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{AgUiEvent, ThreadUsage};
use serde_json::{Value, json};

use crate::agents::driver::EngineEvent;

#[path = "opencode_delta_compaction.rs"]
mod compaction;
#[cfg(test)]
#[path = "opencode_delta_compaction_tests.rs"]
mod compaction_tests;

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn count(value: &Value, keys: &[&str]) -> u64 {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_u64))
        .unwrap_or(0)
}

/// Progress output can be large; cap what becomes UI text without splitting a character.
const MAX_PROGRESS_CHARS: usize = 16 * 1024;

fn capped_progress(text: &str) -> String {
    if text.chars().count() <= MAX_PROGRESS_CHARS {
        text.to_owned()
    } else {
        text.chars().take(MAX_PROGRESS_CHARS).collect()
    }
}

/// One OpenCode run's events in order.
#[derive(Default)]
pub(crate) struct OpenCodeMapper {
    text: Option<String>,
    reasoning: Option<String>,
    /// Tool name by call id, from `session.tool.input.started`.
    names: BTreeMap<String, String>,
    /// Open tool calls in start order, for a run that ends mid-tool.
    tools: Vec<(String, String)>,
    completed: BTreeSet<String>,
    streamed_text: BTreeSet<String>,
    streamed_reasoning: BTreeSet<String>,
    /// Cumulative usage from `session.usage.updated`, authoritative when present.
    usage_absolute: Option<TokenCounts>,
    /// Step usage from `session.step.ended`, a fallback only when no cumulative update came.
    usage_steps: TokenCounts,
    usage_steps_seen: bool,
    /// Summary text streamed by `session.compaction.delta` for the active compaction; a safe
    /// preview fallback only, never assistant text and never a covered-history count.
    compaction_delta: String,
    context_window: Option<u64>,
    result_usage: Option<TokenCounts>,
    result_context_window: Option<u64>,
}

/// OpenCode's token shape (`input`, `output`, `reasoning`, `cache: {read, write}`), as the
/// engine host forwards it. Cached prompt tokens count as input (the host's context figure
/// does the same); `reasoning` is reported alongside output, not added to it, so it is never
/// counted twice and an output that already includes it stays exact.
#[derive(Clone, Copy, Debug, Default)]
struct TokenCounts {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    reasoning: u64,
    cost_usd: Option<f64>,
}

impl TokenCounts {
    fn prompt_tokens(self) -> u64 {
        self.input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
    }

    fn total(self) -> u64 {
        self.prompt_tokens().saturating_add(self.output)
    }

    fn add(&mut self, other: Self) {
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.reasoning = self.reasoning.saturating_add(other.reasoning);
        if self.cost_usd.is_none() {
            self.cost_usd = other.cost_usd;
        }
    }
}

fn counts(usage: &Value) -> TokenCounts {
    let cache = usage.get("cache");
    let cache_count = |keys: &[&str]| {
        cache
            .map(|cache| count(cache, keys))
            .unwrap_or_else(|| count(usage, keys))
    };
    TokenCounts {
        input: count(usage, &["input", "inputTokens", "input_tokens"]),
        output: count(usage, &["output", "outputTokens", "output_tokens"]),
        cache_read: cache_count(&["read", "cacheRead", "cache_read"]),
        cache_write: cache_count(&["write", "cacheWrite", "cache_write"]),
        reasoning: count(usage, &["reasoning", "reasoningTokens", "reasoning_tokens"]),
        cost_usd: usage
            .get("costUsd")
            .or_else(|| usage.get("cost_usd"))
            .or_else(|| usage.get("cost"))
            .and_then(Value::as_f64),
    }
}

impl OpenCodeMapper {
    /// The host's `runDone.result.usage` (OpenCode's token shape), which is the run total.
    pub(crate) fn note_result_usage(&mut self, usage: Option<&Value>) {
        if let Some(usage) = usage {
            self.result_usage = Some(counts(usage));
            self.result_context_window = usage
                .get("contextWindow")
                .or_else(|| usage.get("context_window"))
                .and_then(Value::as_u64)
                .filter(|&window| window > 0);
        }
    }

    /// The context window read through the host `"usage"` RPC after the run: OpenCode's
    /// `runDone` usage has no context figure. Ignored when unknown; a value from `runDone`
    /// or `session.usage.updated` still takes precedence.
    pub(crate) fn note_context_window(&mut self, window: Option<u64>) {
        if let Some(window) = window.filter(|&window| window > 0) {
            self.context_window = Some(window);
        }
    }

    pub(crate) fn map(&mut self, update: &Value) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        let data = update.get("data").unwrap_or(&Value::Null);
        match field(update, "type") {
            Some("session.text.started") => {
                let id = self.message_id("text", data);
                self.close_reasoning(&mut events);
                self.open_text(id, &mut events);
            }
            Some("session.text.delta") => {
                let id = self.message_id("text", data);
                if let Some(delta) = field(data, "delta").filter(|text| !text.is_empty()) {
                    self.streamed_text.insert(id.clone());
                    self.close_reasoning(&mut events);
                    self.open_text(id.clone(), &mut events);
                    events.push(
                        AgUiEvent::TextMessageContent {
                            message_id: id,
                            delta: delta.to_owned(),
                        }
                        .into(),
                    );
                }
            }
            Some("session.text.ended") => {
                let id = self.message_id("text", data);
                if self.streamed_text.insert(id.clone())
                    && let Some(text) = field(data, "text").filter(|text| !text.is_empty())
                {
                    self.open_text(id.clone(), &mut events);
                    events.push(
                        AgUiEvent::TextMessageContent {
                            message_id: id.clone(),
                            delta: text.to_owned(),
                        }
                        .into(),
                    );
                }
                if self.text.as_deref() == Some(id.as_str()) {
                    self.close_text(&mut events);
                }
            }
            Some("session.reasoning.started") => {
                let id = self.message_id("reasoning", data);
                self.close_text(&mut events);
                self.open_reasoning(id, &mut events);
            }
            Some("session.reasoning.delta") => {
                let id = self.message_id("reasoning", data);
                if let Some(delta) = field(data, "delta").filter(|text| !text.is_empty()) {
                    self.streamed_reasoning.insert(id.clone());
                    self.close_text(&mut events);
                    self.open_reasoning(id.clone(), &mut events);
                    events.push(
                        AgUiEvent::ReasoningMessageContent {
                            message_id: id,
                            delta: delta.to_owned(),
                        }
                        .into(),
                    );
                }
            }
            Some("session.reasoning.ended") => {
                let id = self.message_id("reasoning", data);
                if self.streamed_reasoning.insert(id.clone())
                    && let Some(text) = field(data, "text").filter(|text| !text.is_empty())
                {
                    self.open_reasoning(id.clone(), &mut events);
                    events.push(
                        AgUiEvent::ReasoningMessageContent {
                            message_id: id.clone(),
                            delta: text.to_owned(),
                        }
                        .into(),
                    );
                }
                if self.reasoning.as_deref() == Some(id.as_str()) {
                    self.close_reasoning(&mut events);
                }
            }
            Some("session.tool.input.started") => {
                if let (Some(id), Some(name)) = (field(data, "id"), field(data, "name")) {
                    self.names.insert(id.to_owned(), name.to_owned());
                }
            }
            Some("session.tool.called") => self.open_tool(data, &mut events),
            Some("session.tool.success") => self.close_tool(data, None, &mut events),
            Some("session.tool.failed") => {
                let message = data
                    .get("error")
                    .and_then(|error| {
                        field(error, "message")
                            .or_else(|| error.as_str())
                            .or_else(|| field(error, "type"))
                    })
                    .or_else(|| field(data, "message"))
                    .unwrap_or("The tool failed.");
                self.close_tool(data, Some(message), &mut events);
            }
            Some("session.tool.progress") => {
                if let Some(call_id) = field(data, "id").filter(|id| !id.is_empty()) {
                    let metadata = data.get("metadata");
                    // Some tool progress carries a text chunk (for example shell output);
                    // it is streamed as tool output, matching the other host families'
                    // `tool.output` convention. Otherwise the progress itself is surfaced
                    // with the tool call id and its status when the host names one; the
                    // real OpenCode events carry only shell/session metadata.
                    let text = metadata
                        .and_then(|metadata| {
                            metadata.get("output").or_else(|| metadata.get("text"))
                        })
                        .or_else(|| data.get("output"))
                        .and_then(Value::as_str)
                        .filter(|text| !text.is_empty());
                    if let Some(text) = text {
                        events.push(
                            AgUiEvent::Custom {
                                name: "tool.output".into(),
                                value: json!({
                                    "toolCallId": call_id,
                                    "delta": capped_progress(text),
                                }),
                            }
                            .into(),
                        );
                    } else {
                        let mut value = json!({ "toolCallId": call_id });
                        if let Some(status) = metadata
                            .and_then(|metadata| field(metadata, "status"))
                            .filter(|status| !status.is_empty())
                        {
                            value["status"] = json!(status);
                        }
                        events.push(
                            AgUiEvent::Custom {
                                name: "tool.progress".into(),
                                value,
                            }
                            .into(),
                        );
                    }
                }
            }
            Some("session.step.ended") | Some("session.step.failed") => {
                if let Some(used) = data.get("tokens") {
                    self.usage_steps.add(counts(used));
                    self.usage_steps_seen = true;
                }
            }
            Some("session.usage.updated") => {
                if let Some(used) = data.get("tokens") {
                    let mut cumulative = counts(used);
                    if cumulative.cost_usd.is_none() {
                        cumulative.cost_usd = data.get("cost").and_then(Value::as_f64);
                    }
                    self.usage_absolute = Some(cumulative);
                    if let Some(window) = used
                        .get("contextWindow")
                        .or_else(|| used.get("context_window"))
                        .and_then(Value::as_u64)
                        .filter(|&window| window > 0)
                    {
                        self.context_window = Some(window);
                    }
                }
            }
            Some("session.compaction.started") => compaction::started(self, data, &mut events),
            Some("session.compaction.delta") => compaction::delta(self, data),
            Some("session.compaction.ended") => compaction::ended(self, data, &mut events),
            Some("session.compaction.failed") => compaction::failed(self, data, &mut events),
            _ => {}
        }
        events
    }

    /// What closes at the end of a run: open messages, every tool left open, then usage once.
    /// A compaction that only started is left running: the run end never invents a checkpoint.
    pub(crate) fn finish(&mut self) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        self.close_text(&mut events);
        self.close_reasoning(&mut events);
        for (call_id, _) in std::mem::take(&mut self.tools) {
            self.completed.insert(call_id.clone());
            events.push(
                AgUiEvent::ToolCallEnd {
                    tool_call_id: call_id,
                }
                .into(),
            );
        }
        if let Some(event) = self.usage_event() {
            events.push(event);
        }
        events
    }

    fn message_id(&self, kind: &str, data: &Value) -> String {
        let message = field(data, "assistantMessageID").unwrap_or("message");
        let ordinal = data.get("ordinal").and_then(Value::as_u64).unwrap_or(0);
        format!("opencode-{kind}-{message}-{ordinal}")
    }

    fn open_tool(&mut self, data: &Value, events: &mut Vec<EngineEvent>) {
        let Some(call_id) = field(data, "id").filter(|id| !id.is_empty()) else {
            return;
        };
        if self.completed.contains(call_id) || self.tools.iter().any(|(open, _)| open == call_id) {
            return;
        }
        self.close_turn(events);
        let name = self
            .names
            .get(call_id)
            .cloned()
            .unwrap_or_else(|| "tool".to_owned());
        self.tools.push((call_id.to_owned(), name.clone()));
        events.push(
            AgUiEvent::ToolCallStart {
                tool_call_id: call_id.to_owned(),
                tool_call_name: name,
            }
            .into(),
        );
        let input = data.get("input").cloned().unwrap_or(Value::Null);
        events.push(
            AgUiEvent::ToolCallArgs {
                tool_call_id: call_id.to_owned(),
                delta: input.to_string(),
            }
            .into(),
        );
    }

    fn close_tool(&mut self, data: &Value, failure: Option<&str>, events: &mut Vec<EngineEvent>) {
        let Some(call_id) = field(data, "id").filter(|id| !id.is_empty()) else {
            return;
        };
        if !self.completed.insert(call_id.to_owned()) {
            return;
        }
        self.close_turn(events);
        if !self.tools.iter().any(|(open, _)| open == call_id) {
            let name = self
                .names
                .get(call_id)
                .cloned()
                .unwrap_or_else(|| "tool".to_owned());
            self.tools.push((call_id.to_owned(), name.clone()));
            events.push(
                AgUiEvent::ToolCallStart {
                    tool_call_id: call_id.to_owned(),
                    tool_call_name: name,
                }
                .into(),
            );
        }
        self.tools.retain(|(open, _)| open != call_id);
        events.push(
            AgUiEvent::ToolCallEnd {
                tool_call_id: call_id.to_owned(),
            }
            .into(),
        );
        let content = match failure {
            Some(message) => message.to_owned(),
            None => match data.get("content") {
                Some(Value::Array(parts)) => parts
                    .iter()
                    .filter_map(|part| field(part, "text"))
                    .collect::<Vec<_>>()
                    .join(""),
                Some(Value::String(text)) => text.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            },
        };
        events.push(
            AgUiEvent::ToolCallResult {
                message_id: format!("opencode-tool-{call_id}"),
                tool_call_id: call_id.to_owned(),
                content,
                role: Some("tool".into()),
            }
            .into(),
        );
        let exit = data
            .get("metadata")
            .and_then(|metadata| metadata.get("exit"))
            .and_then(Value::as_i64);
        if failure.is_some() || exit.is_some_and(|code| code != 0) {
            events.push(
                AgUiEvent::Custom {
                    name: "tool.outcome".into(),
                    value: json!({ "toolCallId": call_id, "outcome": "failure" }),
                }
                .into(),
            );
        }
    }

    fn open_text(&mut self, message_id: String, events: &mut Vec<EngineEvent>) {
        if self.text.as_deref() == Some(message_id.as_str()) {
            return;
        }
        self.close_text(events);
        self.text = Some(message_id.clone());
        events.push(
            AgUiEvent::TextMessageStart {
                message_id,
                role: "assistant".into(),
            }
            .into(),
        );
    }

    fn close_text(&mut self, events: &mut Vec<EngineEvent>) {
        if let Some(message_id) = self.text.take() {
            events.push(AgUiEvent::TextMessageEnd { message_id }.into());
        }
    }

    fn open_reasoning(&mut self, message_id: String, events: &mut Vec<EngineEvent>) {
        if self.reasoning.as_deref() == Some(message_id.as_str()) {
            return;
        }
        self.close_reasoning(events);
        self.reasoning = Some(message_id.clone());
        events.push(
            AgUiEvent::ReasoningMessageStart {
                message_id,
                role: "reasoning".into(),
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

    fn usage_event(&mut self) -> Option<EngineEvent> {
        let context_window = self
            .result_context_window
            .take()
            .or_else(|| self.context_window.take());
        let used = self
            .result_usage
            .take()
            .or_else(|| self.usage_absolute.take())
            .or_else(|| self.usage_steps_seen.then_some(self.usage_steps))?;
        let input = used.prompt_tokens();
        let output = used.output;
        let total = used.total();
        if total == 0 && used.reasoning == 0 {
            return None;
        }
        let mut raw = json!({
            "inputTokens": input,
            "outputTokens": output,
            "tokens": total,
            "cacheReadTokens": used.cache_read,
            "cacheWriteTokens": used.cache_write,
            "reasoningTokens": used.reasoning,
        });
        if let Some(cost) = used.cost_usd {
            raw["costUsd"] = json!(cost);
        }
        Some(EngineEvent::Usage(ThreadUsage {
            total_tokens: Some(total),
            context_window,
            raw,
        }))
    }
}

#[cfg(test)]
#[path = "opencode_delta_tests.rs"]
mod tests;
