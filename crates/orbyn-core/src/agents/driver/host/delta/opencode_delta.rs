//! OpenCode's own event stream (`session.*`) as the engine host passes it through, mapped to
//! timeline events: assistant text and reasoning, tool calls and results, and the turn's token
//! usage. An assistant message is named by its message id and text ordinal, so a repeated start
//! or completion cannot open or close a message twice.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{AgUiEvent, ThreadUsage};
use serde_json::{Value, json};

use crate::agents::driver::EngineEvent;

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn count(value: &Value, keys: &[&str]) -> u64 {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_u64))
        .unwrap_or(0)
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
    usage: (u64, u64),
    context_window: Option<u64>,
    result_usage: Option<(u64, u64)>,
    result_context_window: Option<u64>,
}

fn tokens(usage: &Value) -> (u64, u64) {
    let input = count(usage, &["input", "inputTokens", "input_tokens"]);
    let output = count(usage, &["output", "outputTokens", "output_tokens"])
        + count(usage, &["reasoning", "reasoningTokens"]);
    (input, output)
}

impl OpenCodeMapper {
    /// The host's `runDone.result.usage` (OpenCode's token shape), which is the run total.
    pub(crate) fn note_result_usage(&mut self, usage: Option<&Value>) {
        if let Some(usage) = usage {
            self.result_usage = Some(tokens(usage));
            self.result_context_window = usage
                .get("contextWindow")
                .or_else(|| usage.get("context_window"))
                .and_then(Value::as_u64)
                .filter(|&window| window > 0);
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
                    .and_then(|error| field(error, "message"))
                    .unwrap_or("The tool failed.");
                self.close_tool(data, Some(message), &mut events);
            }
            Some("session.step.ended") => {
                if let Some(used) = data.get("tokens") {
                    let (input, output) = tokens(used);
                    self.usage = (
                        self.usage.0.saturating_add(input),
                        self.usage.1.saturating_add(output),
                    );
                }
            }
            Some("session.usage.updated") => {
                if let Some(used) = data.get("tokens") {
                    self.usage = tokens(used);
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
            _ => {}
        }
        events
    }

    /// What closes at the end of a run: open messages, every tool left open, then usage once.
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
            None => data
                .get("content")
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(|part| field(part, "text"))
                        .collect::<Vec<_>>()
                        .join("")
                })
                .unwrap_or_default(),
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
        let (input, output) = self
            .result_usage
            .take()
            .or_else(|| (self.usage.0.saturating_add(self.usage.1) > 0).then_some(self.usage))?;
        let total = input.saturating_add(output);
        Some(EngineEvent::Usage(ThreadUsage {
            total_tokens: Some(total),
            context_window,
            raw: json!({
                "inputTokens": input,
                "outputTokens": output,
                "tokens": total,
            }),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, data: Value) -> Value {
        json!({ "type": kind, "data": data })
    }

    #[test]
    fn text_tool_and_usage_map_to_timeline_events() {
        let mut mapper = OpenCodeMapper::default();
        let start = mapper.map(&event(
            "session.text.started",
            json!({ "assistantMessageID": "m1", "ordinal": 0 }),
        ));
        assert!(matches!(
            start[0],
            EngineEvent::Agui(AgUiEvent::TextMessageStart { .. })
        ));
        let delta = mapper.map(&event(
            "session.text.delta",
            json!({ "assistantMessageID": "m1", "ordinal": 0, "delta": "hello " }),
        ));
        assert!(matches!(
            &delta[0],
            EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) if delta == "hello "
        ));
        // A completion repeats no text that deltas already carried.
        let ended = mapper.map(&event(
            "session.text.ended",
            json!({ "assistantMessageID": "m1", "ordinal": 0, "text": "hello " }),
        ));
        assert!(
            !ended.iter().any(|event| matches!(
                event,
                EngineEvent::Agui(AgUiEvent::TextMessageContent { .. })
            )),
            "a completion repeats no text that deltas already carried: {ended:?}"
        );
        assert!(
            ended
                .iter()
                .any(|event| matches!(event, EngineEvent::Agui(AgUiEvent::TextMessageEnd { .. })))
        );
        mapper.map(&event(
            "session.tool.input.started",
            json!({ "id": "call-1", "name": "shell" }),
        ));
        let tool = mapper.map(&event(
            "session.tool.called",
            json!({ "id": "call-1", "input": { "command": "echo hi" } }),
        ));
        assert!(tool.iter().any(|e| matches!(
            e,
            EngineEvent::Agui(AgUiEvent::ToolCallStart { tool_call_name, .. }) if tool_call_name == "shell"
        )));
        let done = mapper.map(&event(
            "session.tool.success",
            json!({ "id": "call-1", "content": [{ "type": "text", "text": "hi\n" }], "metadata": { "exit": 0 } }),
        ));
        assert!(done.iter().any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallResult { content, .. }) if content == "hi\n")));
        assert!(
            done.iter()
                .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallEnd { .. })))
        );
        mapper.map(&event(
            "session.usage.updated",
            json!({ "tokens": { "input": 100, "output": 20, "reasoning": 5 } }),
        ));
        let finished = mapper.finish();
        assert!(finished.iter().any(|e| matches!(
            e,
            EngineEvent::Usage(usage) if usage.total_tokens == Some(125)
        )));
    }

    #[test]
    fn a_failed_tool_records_a_failure_outcome_and_no_text_is_duplicated() {
        let mut mapper = OpenCodeMapper::default();
        let ended = mapper.map(&event(
            "session.text.ended",
            json!({ "assistantMessageID": "m2", "ordinal": 1, "text": "done" }),
        ));
        assert!(ended.iter().any(|e| matches!(
            e,
            EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) if delta == "done"
        )));
        let failed = mapper.map(&event(
            "session.tool.failed",
            json!({ "id": "call-2", "error": { "message": "boom" } }),
        ));
        assert!(failed.iter().any(|e| matches!(
            e,
            EngineEvent::Agui(AgUiEvent::Custom { name, value })
                if name == "tool.outcome" && value["outcome"] == "failure"
        )));
        assert!(failed.iter().any(|e| matches!(
            e,
            EngineEvent::Agui(AgUiEvent::ToolCallResult { content, .. }) if content == "boom"
        )));
        let open = mapper.map(&event(
            "session.tool.called",
            json!({ "id": "call-3", "input": {} }),
        ));
        assert!(
            open.iter()
                .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallStart { .. })))
        );
        let closed = mapper.finish();
        assert!(
            closed
                .iter()
                .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallEnd { .. })))
        );
    }
}
