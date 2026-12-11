//! Muse Code's `{method, params}` notifications to timeline events. The host passes the
//! `muse serve` notification through untouched, so this mapper reads the item stream:
//! agent messages, reasoning summaries, tool calls and the turn's token usage.

use std::collections::BTreeSet;

use orbyn_contracts::{AgUiEvent, ThreadUsage};
use serde_json::{Value, json};

use crate::agents::driver::EngineEvent;

/// What a Muse run sends, in item order. An item id names one message, so a repeated
/// start or completion cannot open or close it twice.
#[derive(Default)]
pub(crate) struct MuseMapper {
    text: Option<String>,
    reasoning: Option<String>,
    /// Open tool calls in start order, for a run that ends mid-tool.
    tools: Vec<(String, String)>,
    completed: BTreeSet<String>,
    streamed_text: BTreeSet<String>,
    usage: (u64, u64),
    context_window: Option<u64>,
    result_usage: Option<(u64, u64)>,
    result_context_window: Option<u64>,
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn text_id(item: &str) -> String {
    format!("muse-text-{item}")
}

fn reasoning_id(item: &str) -> String {
    format!("muse-reasoning-{item}")
}

impl MuseMapper {
    /// The host's `runDone.result.usage`, which is the run total and wins over notifications.
    pub(crate) fn note_result_usage(&mut self, usage: Option<&Value>) {
        if let Some(usage) = usage {
            let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
            self.result_usage = Some((count("inputTokens"), count("outputTokens")));
            self.result_context_window = usage
                .get("contextWindow")
                .or_else(|| usage.get("context_window"))
                .and_then(Value::as_u64)
                .filter(|&w| w > 0);
        }
    }

    pub(crate) fn map(&mut self, update: &Value) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        let params = update.get("params").unwrap_or(&Value::Null);
        match field(update, "method") {
            Some(method @ ("item/started" | "item/completed" | "item/updated")) => {
                let Some(item) = params.get("item") else {
                    return events;
                };
                match field(item, "kind") {
                    Some("agentMessage") => self.agent_message(method, item, &mut events),
                    Some("reasoning") => self.reasoning(method, item, &mut events),
                    Some("toolCall") => self.tool_call(method, item, &mut events),
                    Some("compaction") => self.compaction(method, item, &mut events),
                    _ => {}
                }
            }
            Some("item/delta") => self.delta(params, &mut events),
            Some("session/tokenUsage") => self.note_usage(params),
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

    fn agent_message(&mut self, method: &str, item: &Value, events: &mut Vec<EngineEvent>) {
        let Some(item_id) = field(item, "itemId").filter(|id| !id.is_empty()) else {
            return;
        };
        let message_id = text_id(item_id);
        if method == "item/completed" {
            if self.text.as_deref() == Some(message_id.as_str()) {
                self.close_text(events);
            }
            if self.streamed_text.insert(item_id.to_owned())
                && let Some(text) = field(item, "text").filter(|text| !text.is_empty())
            {
                events.push(
                    AgUiEvent::TextMessageStart {
                        message_id: message_id.clone(),
                        role: "assistant".into(),
                    }
                    .into(),
                );
                events.push(
                    AgUiEvent::TextMessageContent {
                        message_id: message_id.clone(),
                        delta: text.to_owned(),
                    }
                    .into(),
                );
                events.push(AgUiEvent::TextMessageEnd { message_id }.into());
            }
            return;
        }
        if method == "item/started" {
            self.close_reasoning(events);
            self.open_text(message_id, events);
        }
    }

    fn reasoning(&mut self, method: &str, item: &Value, events: &mut Vec<EngineEvent>) {
        let Some(item_id) = field(item, "itemId").filter(|id| !id.is_empty()) else {
            return;
        };
        let message_id = reasoning_id(item_id);
        if method == "item/completed" {
            if self.reasoning.as_deref() == Some(message_id.as_str()) {
                self.close_reasoning(events);
            }
            return;
        }
        if method == "item/started" {
            self.close_text(events);
            self.open_reasoning(message_id, events);
        }
    }

    fn delta(&mut self, params: &Value, events: &mut Vec<EngineEvent>) {
        let Some(item_id) = field(params, "itemId").filter(|id| !id.is_empty()) else {
            return;
        };
        let Some(delta) = field(params, "delta").filter(|text| !text.is_empty()) else {
            return;
        };
        let Some(name) = field(params, "field") else {
            return;
        };
        if name == "text" {
            let message_id = text_id(item_id);
            self.streamed_text.insert(item_id.to_owned());
            self.close_reasoning(events);
            self.open_text(message_id.clone(), events);
            events.push(
                AgUiEvent::TextMessageContent {
                    message_id,
                    delta: delta.to_owned(),
                }
                .into(),
            );
        } else if name.starts_with("summary") {
            let message_id = reasoning_id(item_id);
            self.close_text(events);
            self.open_reasoning(message_id.clone(), events);
            events.push(
                AgUiEvent::ReasoningMessageContent {
                    message_id,
                    delta: delta.to_owned(),
                }
                .into(),
            );
        }
    }

    fn tool_call(&mut self, method: &str, item: &Value, events: &mut Vec<EngineEvent>) {
        let Some(call_id) = field(item, "callId").filter(|id| !id.is_empty()) else {
            return;
        };
        if method == "item/completed" {
            if self.completed.contains(call_id) {
                return;
            }
            self.close_turn(events);
            self.open_tool(call_id, item, events);
            self.completed.insert(call_id.to_owned());
            self.tools.retain(|(open, _)| open != call_id);
            events.push(
                AgUiEvent::ToolCallEnd {
                    tool_call_id: call_id.to_owned(),
                }
                .into(),
            );
            let output = field(item, "visibleOutput")
                .or_else(|| field(item, "output"))
                .unwrap_or_default();
            events.push(
                AgUiEvent::ToolCallResult {
                    message_id: format!("muse-tool-{call_id}"),
                    tool_call_id: call_id.to_owned(),
                    content: output.to_owned(),
                    role: Some("tool".into()),
                }
                .into(),
            );
            if let Ok(output) = serde_json::from_str::<Value>(output)
                && output
                    .get("exit_code")
                    .and_then(Value::as_i64)
                    .is_some_and(|code| code != 0)
            {
                events.push(
                    AgUiEvent::Custom {
                        name: "tool.outcome".into(),
                        value: json!({ "toolCallId": call_id, "outcome": "failure" }),
                    }
                    .into(),
                );
            }
            return;
        }
        if method == "item/started" {
            self.close_turn(events);
            self.open_tool(call_id, item, events);
        }
    }

    fn open_tool(&mut self, call_id: &str, item: &Value, events: &mut Vec<EngineEvent>) {
        if self.completed.contains(call_id) || self.tools.iter().any(|(open, _)| open == call_id) {
            return;
        }
        let name = field(item, "tool").unwrap_or("tool").to_owned();
        self.tools.push((call_id.to_owned(), name.clone()));
        events.push(
            AgUiEvent::ToolCallStart {
                tool_call_id: call_id.to_owned(),
                tool_call_name: name,
            }
            .into(),
        );
        events.push(
            AgUiEvent::ToolCallArgs {
                tool_call_id: call_id.to_owned(),
                delta: field(item, "args").unwrap_or_default().to_owned(),
            }
            .into(),
        );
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

    fn compaction(&mut self, method: &str, item: &Value, events: &mut Vec<EngineEvent>) {
        let trigger = field(item, "trigger").unwrap_or("auto");
        if method == "item/started" {
            events.push(
                AgUiEvent::Custom {
                    name: "context.compacting".into(),
                    value: json!({ "trigger": trigger }),
                }
                .into(),
            );
            return;
        }
        if method != "item/completed" || field(item, "status") == Some("inProgress") {
            return;
        }
        self.close_turn(events);
        let status = field(item, "status");
        let outcome = field(item, "outcome");
        if status == Some("cancelled") {
            events.push(
                AgUiEvent::Custom {
                    name: "context.compaction_failed".into(),
                    value: json!({
                        "trigger": trigger,
                        "cancelled": true,
                        "message": field(item, "failureReason")
                            .or_else(|| field(item, "reason"))
                            .unwrap_or("Context compaction was cancelled."),
                    }),
                }
                .into(),
            );
            return;
        }
        if status == Some("failed") || outcome.is_some_and(|value| value != "compacted") {
            let message = field(item, "failureReason")
                .or_else(|| field(item, "reason"))
                .or(outcome)
                .unwrap_or("Context compaction failed.");
            events.push(
                AgUiEvent::Custom {
                    name: "context.compaction_failed".into(),
                    value: json!({
                        "trigger": trigger,
                        "cancelled": false,
                        "message": message,
                    }),
                }
                .into(),
            );
            return;
        }
        let summary = field(item, "text")
            .or_else(|| field(item, "reason"))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut payload = serde_json::Map::new();
        payload.insert("trigger".into(), json!(trigger));
        if let Some(summary) = summary {
            payload.insert("summary".into(), json!(summary));
        }
        events.push(
            AgUiEvent::Custom {
                name: "context.compacted".into(),
                value: Value::Object(payload),
            }
            .into(),
        );
    }

    fn note_usage(&mut self, params: &Value) {
        let usage = params.get("usage").unwrap_or(params);
        let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
        self.usage = (
            self.usage.0.saturating_add(count("inputTokens")),
            self.usage.1.saturating_add(count("outputTokens")),
        );
        if let Some(window) = usage
            .get("contextWindow")
            .or_else(|| usage.get("context_window"))
            .or_else(|| params.get("contextWindow"))
            .or_else(|| params.get("context_window"))
            .and_then(Value::as_u64)
            .filter(|&w| w > 0)
        {
            self.context_window = Some(window);
        }
    }

    fn usage_event(&mut self) -> Option<EngineEvent> {
        let context_window = self
            .result_context_window
            .take()
            .or_else(|| self.context_window.take());
        let (in_t, out_t) = self
            .result_usage
            .take()
            .or_else(|| (self.usage.0.saturating_add(self.usage.1) > 0).then_some(self.usage))?;
        let total = in_t.saturating_add(out_t);
        Some(EngineEvent::Usage(ThreadUsage {
            total_tokens: Some(total),
            context_window,
            raw: json!({
                "inputTokens": in_t,
                "outputTokens": out_t,
                "tokens": total,
            }),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::MuseMapper;
    use crate::agents::driver::EngineEvent;
    use orbyn_contracts::AgUiEvent;
    use serde_json::Value;

    /// Every notification a recorded `muse serve` transcript sent, in order (T3 Code's MIT recordings,
    /// `engine-host/test/fixtures/NOTICE`). A line that does not parse fails the test.
    fn notifications(name: &str) -> Vec<Value> {
        let path = format!(
            "{}/../../engine-host/test/fixtures/muse/{name}.ndjson",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
        text.lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("a fixture line"))
            .filter(|line| line["type"] == "emit_inbound")
            .map(|line| line["frame"].clone())
            .filter(|frame| frame.get("method").is_some())
            .collect()
    }

    fn replay(name: &str) -> Vec<EngineEvent> {
        let mut mapper = MuseMapper::default();
        let mut events: Vec<EngineEvent> = notifications(name)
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
    fn a_recorded_workflow_run_opens_and_closes_everything_it_shows() {
        let events = replay("workflow");
        let opened = |events: &[EngineEvent]| {
            (
                count(events, |e| matches!(e, AgUiEvent::TextMessageStart { .. })),
                count(events, |e| {
                    matches!(e, AgUiEvent::ReasoningMessageStart { .. })
                }),
                count(events, |e| matches!(e, AgUiEvent::ToolCallStart { .. })),
            )
        };
        let closed = (
            count(&events, |e| matches!(e, AgUiEvent::TextMessageEnd { .. })),
            count(&events, |e| {
                matches!(e, AgUiEvent::ReasoningMessageEnd { .. })
            }),
            count(&events, |e| matches!(e, AgUiEvent::ToolCallEnd { .. })),
        );
        assert_eq!(opened(&events), closed, "nothing is left open");
        let (texts, reasonings, tools) = opened(&events);
        assert!(
            texts >= 1 && reasonings >= 1 && tools >= 1,
            "{texts} {reasonings} {tools}"
        );
        assert!(
            count(
                &events,
                |e| matches!(e, AgUiEvent::TextMessageContent { delta, .. } if !delta.is_empty())
            ) >= 1,
            "the agent's text reaches the timeline"
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, EngineEvent::Usage(_))),
            "the token usage notifications give one usage event"
        );
    }

    #[test]
    fn a_recorded_permission_run_shows_its_tool_and_its_answer() {
        let events = replay("permission");
        assert_eq!(
            count(&events, |e| matches!(e, AgUiEvent::ToolCallStart { .. })),
            count(&events, |e| matches!(e, AgUiEvent::ToolCallEnd { .. })),
        );
        assert!(count(&events, |e| matches!(e, AgUiEvent::ToolCallResult { .. })) >= 1);
        assert!(count(&events, |e| matches!(e, AgUiEvent::TextMessageStart { .. })) >= 1);
    }

    #[test]
    fn a_run_that_ends_mid_tool_closes_it_without_a_result() {
        let mut mapper = MuseMapper::default();
        let started = serde_json::json!({
            "method": "item/started",
            "params": { "item": { "kind": "toolCall", "callId": "c1", "tool": "shell", "args": "{}" } }
        });
        assert_eq!(mapper.map(&started).len(), 2);
        assert_eq!(
            mapper.map(&started).len(),
            0,
            "a repeated start opens nothing"
        );
        let closing = mapper.finish();
        // A call the engine never answered is closed and nothing else is claimed, as the Claude and
        // ACP mappers already do: the timeline reads `No result reported · ended without one` on a
        // run that ended normally and `Outcome unknown · run interrupted` on one that was stopped
        // (C4 rows, #1701). It used to be reported as a failure with a made-up result.
        assert_eq!(closing.len(), 1, "only the end is added: {closing:?}");
        assert_eq!(
            count(&closing, |e| matches!(e, AgUiEvent::ToolCallEnd { .. })),
            1
        );
        assert_eq!(
            count(&closing, |e| matches!(e, AgUiEvent::ToolCallResult { .. })),
            0,
            "no result is invented for a call nobody answered"
        );
        assert_eq!(
            count(
                &closing,
                |e| matches!(e, AgUiEvent::Custom { name, .. } if name == "tool.outcome")
            ),
            0,
            "an unanswered call is not a failure"
        );
        assert!(
            mapper.finish().is_empty(),
            "the second finish has nothing left"
        );
    }

    #[test]
    fn usage_preserves_input_and_output_tokens_in_raw() {
        let mut mapper = MuseMapper::default();
        mapper.map(&serde_json::json!({
            "method": "session/tokenUsage",
            "params": { "usage": { "inputTokens": 30, "outputTokens": 12 } }
        }));
        mapper.map(&serde_json::json!({
            "method": "session/tokenUsage",
            "params": { "usage": { "inputTokens": 20, "outputTokens": 8 } }
        }));
        let events = mapper.finish();
        assert!(matches!(
            events.as_slice(),
            [EngineEvent::Usage(usage)]
                if usage.total_tokens == Some(70)
                    && usage.raw["inputTokens"] == 50
                    && usage.raw["outputTokens"] == 20
                    && usage.raw["tokens"] == 70
        ));

        let mut mapper = MuseMapper::default();
        mapper.note_result_usage(Some(&serde_json::json!({
            "inputTokens": 100,
            "outputTokens": 25
        })));
        let events = mapper.finish();
        assert!(matches!(
            events.as_slice(),
            [EngineEvent::Usage(usage)]
                if usage.total_tokens == Some(125)
                    && usage.raw["inputTokens"] == 100
                    && usage.raw["outputTokens"] == 25
                    && usage.raw["tokens"] == 125
        ));
    }

    #[test]
    fn compaction_items_and_context_window_map_cleanly() {
        let mut mapper = MuseMapper::default();
        let started = mapper.map(&serde_json::json!({
            "method": "item/started",
            "params": { "item": { "kind": "compaction", "itemId": "c1", "status": "inProgress" } }
        }));
        assert!(matches!(
            started.as_slice(),
            [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
                if name == "context.compacting" && value["trigger"] == "auto"
        ));

        let completed = mapper.map(&serde_json::json!({
            "method": "item/completed",
            "params": { "item": { "kind": "compaction", "itemId": "c1", "status": "completed", "outcome": "compacted", "text": "Compacted summary" } }
        }));
        assert!(matches!(
            completed.as_slice(),
            [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
                if name == "context.compacted" && value["summary"] == "Compacted summary"
        ));

        let failed = mapper.map(&serde_json::json!({
            "method": "item/completed",
            "params": { "item": { "kind": "compaction", "itemId": "c2", "status": "completed", "outcome": "skipped", "reason": "nothing to compact" } }
        }));
        assert!(matches!(
            failed.as_slice(),
            [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
                if name == "context.compaction_failed"
                    && value["cancelled"] == false
                    && value["message"] == "nothing to compact"
        ));

        mapper.map(&serde_json::json!({
            "method": "session/tokenUsage",
            "params": { "usage": { "inputTokens": 40, "outputTokens": 10, "contextWindow": 128_000 } }
        }));
        let finished = mapper.finish();
        assert!(matches!(
            finished.as_slice(),
            [EngineEvent::Usage(usage)]
                if usage.total_tokens == Some(50) && usage.context_window == Some(128_000)
        ));
    }
}
