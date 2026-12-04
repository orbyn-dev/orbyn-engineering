//! Pi's own events to timeline events. The host passes each `pi --mode rpc` event through untouched
//! (only `agent_end` loses its message list), so this mapper reads the assistant message stream
//! (`message_update`: text and thinking), the tool executions and the run's token usage.

use std::collections::BTreeSet;

use orbyn_contracts::{AgUiEvent, ThreadUsage};
use serde_json::{Value, json};

use crate::agents::driver::EngineEvent;

const INTERRUPTED: &str = "Interrupted before a result.";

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
    result_usage: Option<u64>,
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

impl PiMapper {
    /// The host's `runDone.result.usage`: the run total, summed over its assistant messages.
    pub(crate) fn note_result_usage(&mut self, usage: Option<&Value>) {
        if let Some(usage) = usage {
            let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
            self.result_usage = Some(count("inputTokens").saturating_add(count("outputTokens")));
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
            Some("turn_end" | "agent_end") => self.close_turn(&mut events),
            _ => {}
        }
        events
    }

    /// What closes at the end of a run: open messages, every tool left open, then usage once.
    pub(crate) fn finish(&mut self) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        self.close_turn(&mut events);
        for call_id in std::mem::take(&mut self.tools) {
            self.completed.insert(call_id.clone());
            events.push(
                AgUiEvent::Custom {
                    name: "tool.outcome".into(),
                    value: json!({
                        "toolCallId": call_id,
                        "outcome": "failure",
                        "interrupted": true,
                    }),
                }
                .into(),
            );
            events.push(
                AgUiEvent::ToolCallResult {
                    message_id: format!("pi-tool-{call_id}"),
                    tool_call_id: call_id.clone(),
                    content: INTERRUPTED.into(),
                    role: Some("tool".into()),
                }
                .into(),
            );
            events.push(
                AgUiEvent::ToolCallEnd {
                    tool_call_id: call_id,
                }
                .into(),
            );
        }
        if let Some(total) = self.result_usage.take().filter(|total| *total > 0) {
            events.push(EngineEvent::Usage(ThreadUsage {
                total_tokens: Some(total),
                context_window: None,
                raw: json!({ "tokens": total }),
            }));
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
}

#[cfg(test)]
mod tests {
    use super::PiMapper;
    use crate::agents::driver::EngineEvent;
    use orbyn_contracts::AgUiEvent;
    use serde_json::{Value, json};

    /// Every event a recorded Pi transcript sent, in order (T3 Code's MIT recordings,
    /// `engine-host/test/fixtures/NOTICE`). A line that does not parse fails the test.
    fn events_of(name: &str) -> Vec<Value> {
        let path = format!(
            "{}/../../engine-host/test/fixtures/pi/{name}.ndjson",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
        text.lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("a fixture line"))
            .filter(|line| line["type"] == "emit_inbound")
            .map(|line| line["frame"].clone())
            .filter(|frame| frame["type"] != "response")
            .collect()
    }

    fn replay(name: &str) -> Vec<EngineEvent> {
        let mut mapper = PiMapper::default();
        let mut events: Vec<EngineEvent> = events_of(name)
            .iter()
            .flat_map(|update| mapper.map(update))
            .collect();
        events.extend(mapper.finish());
        events
    }

    fn count(events: &[EngineEvent], wanted: impl Fn(&AgUiEvent) -> bool) -> usize {
        events
            .iter()
            .filter(|event| matches!(event, EngineEvent::Agui(inner) if wanted(inner)))
            .count()
    }

    #[test]
    fn a_recorded_simple_run_shows_its_thinking_and_its_answer_and_closes_both() {
        let events = replay("simple");
        let text: String = events
            .iter()
            .filter_map(|event| match event {
                EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) => {
                    Some(delta.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(text, "fixture simple ok");
        assert_eq!(
            count(&events, |e| matches!(e, AgUiEvent::TextMessageStart { .. })),
            count(&events, |e| matches!(e, AgUiEvent::TextMessageEnd { .. })),
        );
        assert_eq!(
            count(&events, |e| matches!(
                e,
                AgUiEvent::ReasoningMessageStart { .. }
            )),
            count(&events, |e| matches!(
                e,
                AgUiEvent::ReasoningMessageEnd { .. }
            )),
        );
        assert!(
            count(&events, |e| matches!(
                e,
                AgUiEvent::ReasoningMessageContent { .. }
            )) >= 1
        );
    }

    #[test]
    fn a_recorded_run_cut_off_mid_tool_marks_the_tool_failed_and_closes_everything() {
        let events = replay("turn_interrupt_mid_tool");
        assert_eq!(
            count(&events, |e| matches!(e, AgUiEvent::ToolCallStart { .. })),
            count(&events, |e| matches!(e, AgUiEvent::ToolCallEnd { .. })),
        );
        assert!(count(&events, |e| matches!(e, AgUiEvent::ToolCallStart { .. })) >= 1);
        assert!(
            count(
                &events,
                |e| matches!(e, AgUiEvent::Custom { name, .. } if name == "tool.outcome")
            ) >= 1,
            "an error result is a failed tool"
        );
    }

    #[test]
    fn a_tool_that_never_ends_is_closed_once_when_the_run_does() {
        let mut mapper = PiMapper::default();
        let started = json!({
            "type": "tool_execution_start",
            "toolCallId": "c1",
            "toolName": "bash",
            "args": { "command": "ls" }
        });
        assert_eq!(mapper.map(&started).len(), 2);
        assert_eq!(
            mapper.map(&started).len(),
            0,
            "a repeated start opens nothing"
        );
        let closing = mapper.finish();
        assert_eq!(
            count(&closing, |e| matches!(e, AgUiEvent::ToolCallEnd { .. })),
            1
        );
        assert!(mapper.finish().is_empty());
    }

    #[test]
    fn the_run_total_from_the_host_is_the_one_usage_event() {
        let mut mapper = PiMapper::default();
        mapper.note_result_usage(Some(&json!({ "inputTokens": 10, "outputTokens": 4 })));
        let events = mapper.finish();
        assert!(matches!(
            events.as_slice(),
            [EngineEvent::Usage(usage)] if usage.total_tokens == Some(14)
        ));
    }
}
