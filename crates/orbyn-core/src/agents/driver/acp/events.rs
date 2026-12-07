use std::collections::{HashMap, HashSet};

use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};

use crate::agents::driver::EngineEvent;
use crate::util::new_id;

/// Maps `session/update` payloads. Text and reasoning chunks each form one
/// message, kept open side by side: a thought chunk leaves the text message open
/// and an assistant chunk leaves the reasoning message open. A role change, a
/// tool call, or `close` ends both.
#[derive(Default)]
pub(crate) struct UpdateMapper {
    text: Option<String>,
    text_role: Option<String>,
    historical_id: Option<u64>,
    reasoning: Option<String>,
    tools: HashSet<String>,
    /// Text already shown for each version 2 `messageId`, so a whole-message
    /// update adds only what a chunk or an earlier update has not.
    shown: HashMap<String, String>,
}

impl UpdateMapper {
    pub(crate) fn historical() -> Self {
        Self {
            historical_id: Some(0),
            ..Self::default()
        }
    }
    fn note_shown(&mut self, update: &Value) {
        let kind = update.get("sessionUpdate").and_then(Value::as_str);
        if !matches!(
            kind,
            Some("agent_message_chunk" | "user_message_chunk" | "agent_thought_chunk")
        ) {
            return;
        }
        if let Some(id) = update.get("messageId").and_then(Value::as_str) {
            self.shown
                .entry(id.to_owned())
                .or_default()
                .push_str(&chunk_text(update));
        }
    }
    /// The text of a whole-message update's content that its message has not shown
    /// yet; `None` when there is none. A replacement that rewrites text already
    /// shown cannot be applied to a streamed message and adds nothing.
    fn unseen_text(&mut self, update: &Value) -> Option<String> {
        let full: String = update
            .get("content")?
            .as_array()?
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect();
        let id = update.get("messageId").and_then(Value::as_str)?;
        let shown = self.shown.entry(id.to_owned()).or_default();
        let delta = full.strip_prefix(shown.as_str())?.to_owned();
        if delta.is_empty() {
            return None;
        }
        // The chunk this becomes records `delta`, so `shown` stays the full text.
        Some(delta)
    }
    fn next_message_id(&mut self) -> String {
        if let Some(next) = &mut self.historical_id {
            *next += 1;
            format!("acp-history-{next}")
        } else {
            new_id()
        }
    }
    pub(crate) fn on_update(&mut self, update: &Value) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        let kind = update.get("sessionUpdate").and_then(Value::as_str);
        if let Some(chunk_kind) = whole_message_chunk_kind(kind) {
            // Version 2's whole-message upsert carries the message's full content
            // array; show the part not yet shown as one chunk of the same message.
            let Some(delta) = self.unseen_text(update) else {
                return events;
            };
            let chunk = json!({
                "sessionUpdate": chunk_kind,
                "messageId": update.get("messageId"),
                "content": { "type": "text", "text": delta },
            });
            return self.on_update(&chunk);
        }
        self.note_shown(update);
        match kind {
            Some("agent_message_chunk" | "user_message_chunk") => {
                let role = if update.get("sessionUpdate").and_then(Value::as_str)
                    == Some("user_message_chunk")
                {
                    "user"
                } else {
                    "assistant"
                };
                if self.text_role.as_deref().is_some_and(|open| open != role) {
                    // A different speaker starts a new round: neither message spans it.
                    self.close_text(&mut events);
                    self.close_reasoning(&mut events);
                }
                self.text_role = Some(role.to_owned());
                let delta = chunk_text(update);
                let id = match &self.text {
                    Some(id) => id.clone(),
                    None => {
                        let id = self.next_message_id();
                        self.text = Some(id.clone());
                        id
                    }
                };
                if !self.tools.contains(&format!("open:{id}")) {
                    self.tools.insert(format!("open:{id}"));
                    events.push(
                        AgUiEvent::TextMessageStart {
                            message_id: id.clone(),
                            role: role.into(),
                        }
                        .into(),
                    );
                }
                events.push(
                    AgUiEvent::TextMessageContent {
                        message_id: id,
                        delta,
                    }
                    .into(),
                );
            }
            Some("agent_thought_chunk") => {
                // Thinking runs alongside an answer that is still being written.
                let delta = chunk_text(update);
                let id = match &self.reasoning {
                    Some(id) => id.clone(),
                    None => {
                        let id = self.next_message_id();
                        self.reasoning = Some(id.clone());
                        id
                    }
                };
                if !self.tools.contains(&format!("open:{id}")) {
                    self.tools.insert(format!("open:{id}"));
                    events.push(
                        AgUiEvent::ReasoningMessageStart {
                            message_id: id.clone(),
                            role: "reasoning".into(),
                        }
                        .into(),
                    );
                }
                events.push(
                    AgUiEvent::ReasoningMessageContent {
                        message_id: id,
                        delta,
                    }
                    .into(),
                );
            }
            Some("tool_call") => {
                self.close_text(&mut events);
                self.close_reasoning(&mut events);
                let id = field(update, "toolCallId");
                self.tools.insert(id.clone());
                events.push(
                    AgUiEvent::ToolCallStart {
                        tool_call_id: id.clone(),
                        tool_call_name: field(update, "title"),
                    }
                    .into(),
                );
                if let Some(input) = update.get("rawInput") {
                    events.push(
                        AgUiEvent::ToolCallArgs {
                            tool_call_id: id,
                            delta: input.to_string(),
                        }
                        .into(),
                    );
                }
            }
            Some("tool_call_update") => {
                let id = field(update, "toolCallId");
                let status = update.get("status").and_then(Value::as_str);
                if matches!(status, Some("completed" | "failed" | "cancelled"))
                    && self.tools.remove(&id)
                {
                    events.push(
                        AgUiEvent::ToolCallEnd {
                            tool_call_id: id.clone(),
                        }
                        .into(),
                    );
                    if let Some(outcome) = match status {
                        Some("completed") => Some("success"),
                        Some("failed") => Some("failure"),
                        _ => None,
                    } {
                        events.push(
                            AgUiEvent::Custom {
                                name: "tool.outcome".into(),
                                value: json!({ "toolCallId": id, "outcome": outcome }),
                            }
                            .into(),
                        );
                    }
                    events.push(
                        AgUiEvent::ToolCallResult {
                            message_id: self.next_message_id(),
                            tool_call_id: id,
                            content: tool_output(update),
                            role: Some("tool".into()),
                        }
                        .into(),
                    );
                }
            }
            Some("available_commands_update") => {
                let listed = update.get("availableCommands").and_then(Value::as_array);
                events.push(EngineEvent::Commands(
                    listed
                        .into_iter()
                        .flatten()
                        .map(|command| (field(command, "name"), field(command, "description")))
                        .filter(|(name, _)| !name.is_empty())
                        .collect(),
                ));
            }
            Some("plan") => {
                let steps: Vec<Value> = update
                    .get("entries")
                    .and_then(Value::as_array)
                    .map(|entries| {
                        entries
                            .iter()
                            .map(|entry| {
                                json!({
                                    "title": field(entry, "content"),
                                    "status": field(entry, "status"),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                events.push(
                    AgUiEvent::ActivitySnapshot {
                        message_id: "plan".into(),
                        activity_type: "plan".into(),
                        content: json!({ "steps": steps }),
                        replace: Some(true),
                    }
                    .into(),
                );
            }
            _ => {}
        }
        events
    }

    fn close_text(&mut self, events: &mut Vec<EngineEvent>) {
        self.text_role = None;
        if let Some(id) = self.text.take() {
            self.tools.remove(&format!("open:{id}"));
            events.push(AgUiEvent::TextMessageEnd { message_id: id }.into());
        }
    }

    fn close_reasoning(&mut self, events: &mut Vec<EngineEvent>) {
        if let Some(id) = self.reasoning.take() {
            self.tools.remove(&format!("open:{id}"));
            events.push(AgUiEvent::ReasoningMessageEnd { message_id: id }.into());
        }
    }

    pub(crate) fn close(&mut self) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        self.close_text(&mut events);
        self.close_reasoning(&mut events);
        for id in self.tools.drain() {
            events.push(AgUiEvent::ToolCallEnd { tool_call_id: id }.into());
        }
        events
    }
}

fn whole_message_chunk_kind(kind: Option<&str>) -> Option<&'static str> {
    match kind? {
        "user_message" => Some("user_message_chunk"),
        "agent_message" => Some("agent_message_chunk"),
        "agent_thought" => Some("agent_thought_chunk"),
        _ => None,
    }
}

fn chunk_text(update: &Value) -> String {
    update
        .pointer("/content/text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub(super) use crate::util::json::text as field;

fn tool_output(update: &Value) -> String {
    if let Some(output) = update.get("rawOutput") {
        return match output {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
    }
    update
        .get("content")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| part.pointer("/content/text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}
