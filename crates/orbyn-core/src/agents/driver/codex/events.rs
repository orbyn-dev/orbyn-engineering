use std::collections::HashMap;

use orbyn_contracts::{AgUiEvent, ThreadGoal, ThreadUsage};
use serde_json::{Value, json};

use super::limits::spent_window_reset;
use super::protocol::{is_invalid_encrypted_content, is_unresumable_error_value};
use super::text;
use crate::agents::driver::{
    EngineEvent, EngineOutcome, ItemRecord, diagnostics, diff_activity, proposed_plan_events,
};
use crate::util::new_id;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ItemKind {
    Message,
    Reasoning,
    Tool,
}

#[derive(Default)]
pub(super) struct Step {
    pub(super) events: Vec<EngineEvent>,
    pub(super) outcome: Option<EngineOutcome>,
}

/// Maps turn notifications to events. It tolerates a `completed` without a
/// `started`, and ignores other threads: Codex sub-agents share this stdio.
/// The run ends only on `turn/completed` for its own turn id.
pub(super) struct TurnMapper {
    session: String,
    pub(super) open: HashMap<String, ItemKind>,
    delivered_text: HashMap<String, bool>,
    pub(super) file_paths: HashMap<String, Vec<String>>,
    last_error: Option<String>,
    /// When the window that has run out resets, from the last limits update.
    limit_reset: Option<i64>,
    /// The turn started for the person's prompt, once known.
    turn: Option<String>,
    /// Whether `context.compacted` has already been emitted for the current compaction/turn.
    compacted_emitted: bool,
    resumed: bool,
    last_error_unresumable: bool,
}

impl TurnMapper {
    pub(super) fn new(session: String) -> Self {
        Self {
            session,
            open: HashMap::new(),
            delivered_text: HashMap::new(),
            file_paths: HashMap::new(),
            last_error: None,
            limit_reset: None,
            turn: None,
            compacted_emitted: false,
            resumed: false,
            last_error_unresumable: false,
        }
    }

    pub(super) fn with_resumed(mut self, resumed: bool) -> Self {
        self.resumed = resumed;
        self
    }

    /// Records the turn started for the person's prompt.
    pub(super) fn set_turn(&mut self, id: &str) {
        self.turn = Some(id.to_owned());
    }

    pub(super) fn on_notification(&mut self, method: &str, params: &Value) -> Step {
        let mut step = Step::default();
        if params
            .get("threadId")
            .and_then(Value::as_str)
            .is_some_and(|thread| thread != self.session)
        {
            return step;
        }
        let item_id = text(params, "itemId").unwrap_or_default();
        let delta = text(params, "delta").unwrap_or_default();
        match method {
            "item/started" => {
                if let Some(item) = params.get("item") {
                    self.item_started(item, &mut step.events);
                }
            }
            "item/completed" => {
                if let Some(item) = params.get("item") {
                    self.item_completed(item, &mut step.events);
                }
            }
            "item/agentMessage/delta" => {
                self.open_message(&item_id, &mut step.events);
                self.delivered_text.insert(item_id.clone(), true);
                step.events.push(
                    AgUiEvent::TextMessageContent {
                        message_id: item_id,
                        delta,
                    }
                    .into(),
                );
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                self.open_reasoning(&item_id, &mut step.events);
                step.events.push(
                    AgUiEvent::ReasoningMessageContent {
                        message_id: item_id,
                        delta,
                    }
                    .into(),
                );
            }
            "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
                step.events.push(
                    AgUiEvent::Custom {
                        name: "tool.output".into(),
                        value: json!({ "toolCallId": item_id, "delta": delta }),
                    }
                    .into(),
                );
            }
            "turn/diff/updated" => {
                let diff = text(params, "diff").unwrap_or_default();
                let mut content = diff_activity(&diff);
                content["diff"] = json!(diff);
                step.events.push(
                    AgUiEvent::ActivitySnapshot {
                        message_id: format!("diff-{}", params_turn(params)),
                        activity_type: "diff".into(),
                        content,
                        replace: Some(true),
                    }
                    .into(),
                );
            }
            "turn/plan/updated" => {
                step.events.push(
                    AgUiEvent::ActivitySnapshot {
                        message_id: format!("plan-{}", params_turn(params)),
                        activity_type: "plan".into(),
                        content: plan_content(params),
                        replace: Some(true),
                    }
                    .into(),
                );
            }
            "error" => {
                let message = params
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("Codex reported an error.")
                    .to_owned();
                if params.get("willRetry").and_then(Value::as_bool) == Some(true) {
                    step.events.push(
                        AgUiEvent::Custom {
                            name: "engine.retrying".into(),
                            value: json!({ "message": diagnostics::outward(&message) }),
                        }
                        .into(),
                    );
                } else {
                    let limited = params
                        .pointer("/error/codexErrorInfo")
                        .is_some_and(|info| info.to_string().contains("usageLimitExceeded"));
                    if limited {
                        let said = params.pointer("/error/resetsAt").and_then(Value::as_i64);
                        step.events.push(EngineEvent::Limited {
                            resets_at: said.or(self.limit_reset),
                        });
                    }
                    if params.get("error").is_some_and(is_unresumable_error_value) {
                        self.last_error_unresumable = true;
                    }
                    self.last_error = Some(message);
                }
            }
            "account/rateLimits/updated" => self.limit_reset = spent_window_reset(params),
            "thread/tokenUsage/updated" => {
                let usage = params.get("tokenUsage").cloned().unwrap_or(Value::Null);
                let report = ThreadUsage {
                    total_tokens: usage
                        .pointer("/last/totalTokens")
                        .or_else(|| usage.pointer("/total/totalTokens"))
                        .and_then(Value::as_u64),
                    context_window: usage.get("modelContextWindow").and_then(Value::as_u64),
                    raw: usage,
                };
                step.events.push(EngineEvent::Usage(report));
            }
            "thread/goal/updated" => {
                step.events
                    .push(EngineEvent::Goal(params.get("goal").map(parse_goal)));
            }
            "thread/goal/cleared" => step.events.push(EngineEvent::Goal(None)),
            "thread/compacted" => {
                if !self.compacted_emitted {
                    self.compacted_emitted = true;
                    step.events.push(
                        AgUiEvent::Custom {
                            name: "context.compacted".into(),
                            value: json!({ "trigger": "manual" }),
                        }
                        .into(),
                    );
                }
            }
            "warning" => {
                step.events.push(
                    AgUiEvent::Custom {
                        name: "engine.warning".into(),
                        value: json!({ "message": text(params, "message") }),
                    }
                    .into(),
                );
            }
            "turn/completed" => {
                let turn = params.get("turn").cloned().unwrap_or(Value::Null);
                // Only the turn started for the person's prompt ends the run. A
                // previous or engine-started turn on this thread is not ours, so
                // a frame with a different id is ignored. A frame with no id
                // cannot be told apart and counts as ours, so a protocol that
                // omits it never hangs the run.
                let theirs = turn
                    .get("id")
                    .and_then(Value::as_str)
                    .or_else(|| params.get("turnId").and_then(Value::as_str));
                if let (Some(ours), Some(theirs)) = (self.turn.as_deref(), theirs)
                    && theirs != ours
                {
                    tracing::debug!(theirs, "ignored a completed turn that is not this run's");
                    return step;
                }
                self.compacted_emitted = false;
                step.outcome = Some(match turn.get("status").and_then(Value::as_str) {
                    Some("completed") => EngineOutcome::Completed,
                    Some("interrupted") => EngineOutcome::Cancelled,
                    _ => {
                        let unresumable = std::mem::take(&mut self.last_error_unresumable)
                            || turn.get("error").is_some_and(is_unresumable_error_value);
                        let message = turn
                            .pointer("/error/message")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .or_else(|| self.last_error.take())
                            .unwrap_or_else(|| "Codex failed the turn.".to_owned());
                        if self.resumed && (unresumable || is_invalid_encrypted_content(&message)) {
                            EngineOutcome::SessionLost
                        } else {
                            EngineOutcome::Failed(diagnostics::outward(&message))
                        }
                    }
                });
            }
            _ => tracing::trace!(%method, "ignored Codex notification"),
        }
        // Output of another turn on this thread (one that ran before the prompt's, or beside it)
        // is shown but is not the engine answering the prompt.
        let theirs = params.get("turnId").and_then(Value::as_str);
        if method != "turn/completed"
            && let (Some(ours), Some(theirs)) = (self.turn.as_deref(), theirs)
            && theirs != ours
        {
            for event in &mut step.events {
                if matches!(event, EngineEvent::Agui(_) | EngineEvent::Item(_)) {
                    let inner = std::mem::replace(event, EngineEvent::Files(Vec::new()));
                    *event = EngineEvent::Leftover(Box::new(inner));
                }
            }
        }
        step
    }

    fn open_message(&mut self, id: &str, events: &mut Vec<EngineEvent>) {
        if self.open.insert(id.to_owned(), ItemKind::Message).is_none() {
            events.push(
                AgUiEvent::TextMessageStart {
                    message_id: id.to_owned(),
                    role: "assistant".into(),
                }
                .into(),
            );
        }
    }

    fn open_reasoning(&mut self, id: &str, events: &mut Vec<EngineEvent>) {
        if self
            .open
            .insert(id.to_owned(), ItemKind::Reasoning)
            .is_none()
        {
            events.push(
                AgUiEvent::ReasoningMessageStart {
                    message_id: id.to_owned(),
                    role: "reasoning".into(),
                }
                .into(),
            );
        }
    }

    fn open_tool(&mut self, id: &str, name: String, args: Value, events: &mut Vec<EngineEvent>) {
        if self.open.insert(id.to_owned(), ItemKind::Tool).is_none() {
            events.push(
                AgUiEvent::ToolCallStart {
                    tool_call_id: id.to_owned(),
                    tool_call_name: name,
                }
                .into(),
            );
            events.push(
                AgUiEvent::ToolCallArgs {
                    tool_call_id: id.to_owned(),
                    delta: args.to_string(),
                }
                .into(),
            );
        }
    }

    fn item_started(&mut self, item: &Value, events: &mut Vec<EngineEvent>) {
        if item.get("type").and_then(Value::as_str) == Some("contextCompaction") {
            self.compacted_emitted = false;
            events.push(
                AgUiEvent::Custom {
                    name: "context.compacting".into(),
                    value: json!({ "trigger": "auto" }),
                }
                .into(),
            );
            return;
        }
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            return;
        };
        match item.get("type").and_then(Value::as_str) {
            Some("agentMessage") => self.open_message(id, events),
            Some("reasoning") => self.open_reasoning(id, events),
            Some("collabAgentToolCall" | "subAgentActivity") => {
                events.push(codex_subagent_activity(id, item));
            }
            Some(kind) => {
                if let Some((name, args)) = tool_shape(kind, item) {
                    if kind == "fileChange" {
                        self.file_paths.insert(id.to_owned(), change_paths(item));
                    }
                    self.open_tool(id, name, args, events);
                }
            }
            None => {}
        }
    }

    fn item_completed(&mut self, item: &Value, events: &mut Vec<EngineEvent>) {
        let kind = item.get("type").and_then(Value::as_str).unwrap_or("item");
        let exit_code = item.get("exitCode").and_then(Value::as_i64);
        let id = item.get("id").and_then(Value::as_str);
        if let Some(id) = id {
            events.push(EngineEvent::Item(ItemRecord {
                id: id.to_owned(),
                kind: kind.to_owned(),
                raw: item.clone(),
                exit_code,
            }));
        } else if kind != "contextCompaction" {
            return;
        }
        if kind == "contextCompaction" {
            if !self.compacted_emitted {
                self.compacted_emitted = true;
                events.push(
                    AgUiEvent::Custom {
                        name: "context.compacted".into(),
                        value: json!({
                            "trigger": "auto",
                            "summary": text(item, "summary").or_else(|| text(item, "text")),
                        }),
                    }
                    .into(),
                );
            }
            return;
        }
        let Some(id) = id else {
            return;
        };
        if kind == "fileChange" {
            events.push(EngineEvent::Files(change_paths(item)));
        }
        if let Some(code) = exit_code {
            events.push(
                AgUiEvent::Custom {
                    name: "tool.finished".into(),
                    value: json!({ "toolCallId": id, "exitCode": code }),
                }
                .into(),
            );
        }
        match item.get("type").and_then(Value::as_str) {
            Some("agentMessage") => {
                self.open_message(id, events);
                if !self.delivered_text.contains_key(id) {
                    events.push(
                        AgUiEvent::TextMessageContent {
                            message_id: id.to_owned(),
                            delta: text(item, "text").unwrap_or_default(),
                        }
                        .into(),
                    );
                }
                self.open.remove(id);
                events.push(
                    AgUiEvent::TextMessageEnd {
                        message_id: id.to_owned(),
                    }
                    .into(),
                );
            }
            // Deltas may not add up to this, so the finished item is the plan.
            Some("plan") => {
                events.extend(proposed_plan_events(
                    id,
                    &text(item, "text").unwrap_or_default(),
                ));
            }
            Some("reasoning") => {
                if self.open.remove(id).is_some() {
                    events.push(
                        AgUiEvent::ReasoningMessageEnd {
                            message_id: id.to_owned(),
                        }
                        .into(),
                    );
                }
            }
            Some("collabAgentToolCall" | "subAgentActivity") => {
                events.push(codex_subagent_activity(id, item));
            }
            Some(kind) => {
                let Some((name, args)) = tool_shape(kind, item) else {
                    return;
                };
                self.open_tool(id, name, args, events);
                let outcome = match (exit_code, item.get("status").and_then(Value::as_str)) {
                    (_, Some("failed")) => Some("failure"),
                    (Some(code), _) if code != 0 => Some("failure"),
                    (Some(0), _) | (None, Some("completed")) => Some("success"),
                    _ => None,
                };
                if let Some(outcome) = outcome {
                    events.push(
                        AgUiEvent::Custom {
                            name: "tool.outcome".into(),
                            value: json!({ "toolCallId": id, "outcome": outcome }),
                        }
                        .into(),
                    );
                }
                self.open.remove(id);
                self.file_paths.remove(id);
                events.push(
                    AgUiEvent::ToolCallEnd {
                        tool_call_id: id.to_owned(),
                    }
                    .into(),
                );
                events.push(
                    AgUiEvent::ToolCallResult {
                        message_id: new_id(),
                        tool_call_id: id.to_owned(),
                        content: tool_output(item),
                        role: Some("tool".into()),
                    }
                    .into(),
                );
            }
            None => {}
        }
    }

    pub(super) fn close_open(&mut self) -> Vec<EngineEvent> {
        self.open
            .drain()
            .map(|(id, kind)| {
                match kind {
                    ItemKind::Message => AgUiEvent::TextMessageEnd { message_id: id },
                    ItemKind::Reasoning => AgUiEvent::ReasoningMessageEnd { message_id: id },
                    ItemKind::Tool => AgUiEvent::ToolCallEnd { tool_call_id: id },
                }
                .into()
            })
            .collect()
    }
}

fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn codex_subagent_activity(id: &str, item: &Value) -> EngineEvent {
    let mut payload = serde_json::Map::new();
    payload.insert("id".into(), json!(id));
    payload.insert(
        "kind".into(),
        item.get("type").cloned().unwrap_or(Value::Null),
    );
    payload.insert(
        "tool".into(),
        item.get("tool").cloned().unwrap_or(Value::Null),
    );
    let status = item
        .get("status")
        .filter(|value| !value.is_null())
        .or_else(|| {
            (item.get("type").and_then(Value::as_str) == Some("subAgentActivity"))
                .then(|| item.get("kind"))
                .flatten()
        })
        .cloned()
        .unwrap_or(Value::Null);
    payload.insert("status".into(), status);
    payload.insert(
        "agentPath".into(),
        item.get("agentPath").cloned().unwrap_or(Value::Null),
    );
    let model = non_empty_str(item.get("model"))
        .or_else(|| non_empty_str(item.pointer("/arguments/model")))
        .or_else(|| non_empty_str(item.pointer("/agent/model")));
    if let Some(model) = model {
        payload.insert("model".into(), json!(model));
    }
    let effort = non_empty_str(item.get("effort"))
        .or_else(|| non_empty_str(item.get("reasoningEffort")))
        .or_else(|| non_empty_str(item.get("reasoning_effort")))
        .or_else(|| non_empty_str(item.pointer("/arguments/reasoning_effort")))
        .or_else(|| non_empty_str(item.pointer("/arguments/effort")));
    if let Some(effort) = effort {
        payload.insert("effort".into(), json!(effort));
    }
    if let Some(agent_thread_id) = non_empty_str(item.get("agentThreadId")) {
        payload.insert("agentThreadId".into(), json!(agent_thread_id));
    }
    AgUiEvent::Custom {
        name: "subagent.activity".into(),
        value: Value::Object(payload),
    }
    .into()
}

pub(super) fn parse_goal(goal: &Value) -> ThreadGoal {
    let number = |key: &str| goal.get(key).and_then(Value::as_u64);
    let status = text(goal, "status").unwrap_or_default();
    ThreadGoal {
        objective: text(goal, "objective").unwrap_or_default(),
        status: match status.as_str() {
            "usageLimited" => "usage_limited".to_owned(),
            "budgetLimited" => "budget_limited".to_owned(),
            _ => status,
        },
        tokens_used: number("tokensUsed"),
        token_budget: number("tokenBudget"),
        seconds_used: number("timeUsedSeconds"),
    }
}

fn params_turn(params: &Value) -> String {
    text(params, "turnId").unwrap_or_default()
}

pub(super) fn plan_content(params: &Value) -> Value {
    let steps: Vec<Value> = params
        .get("plan")
        .and_then(Value::as_array)
        .map(|plan| {
            plan.iter()
                .map(|step| {
                    let status = match step.get("status").and_then(Value::as_str) {
                        Some("inProgress") => "in_progress",
                        Some(other) => other,
                        None => "pending",
                    };
                    json!({ "title": text(step, "step").unwrap_or_default(), "status": status })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({ "steps": steps, "explanation": params.get("explanation") })
}

fn tool_shape(kind: &str, item: &Value) -> Option<(String, Value)> {
    match kind {
        "commandExecution" => Some((
            "command".to_owned(),
            json!({ "command": item.get("command"), "cwd": item.get("cwd") }),
        )),
        "fileChange" => Some((
            "file_change".to_owned(),
            json!({ "paths": change_paths(item) }),
        )),
        "mcpToolCall" => Some((
            format!(
                "{}.{}",
                text(item, "server").unwrap_or_default(),
                text(item, "tool").unwrap_or_default()
            ),
            item.get("arguments").cloned().unwrap_or(Value::Null),
        )),
        "dynamicToolCall" => Some((
            text(item, "tool").unwrap_or_else(|| "tool".to_owned()),
            item.get("arguments").cloned().unwrap_or(Value::Null),
        )),
        "webSearch" => Some((
            "web_search".to_owned(),
            json!({ "query": item.get("query") }),
        )),
        "imageView" => Some(("image_view".to_owned(), json!({ "path": item.get("path") }))),
        _ => None,
    }
}

fn change_paths(item: &Value) -> Vec<String> {
    item.get("changes")
        .and_then(Value::as_array)
        .map(|changes| {
            changes
                .iter()
                .filter_map(|change| text(change, "path"))
                .collect()
        })
        .unwrap_or_default()
}

fn tool_output(item: &Value) -> String {
    for key in ["aggregatedOutput", "error"] {
        if let Some(value) = item.get(key).filter(|value| !value.is_null()) {
            return match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
        }
    }
    item.get("result")
        .filter(|value| !value.is_null())
        .map_or_else(
            || text(item, "status").unwrap_or_default(),
            Value::to_string,
        )
}
