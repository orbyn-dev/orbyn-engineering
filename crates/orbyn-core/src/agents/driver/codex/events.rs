use std::collections::HashMap;

use orbyn_contracts::{AgUiEvent, Question, ThreadGoal, ThreadUsage};
use serde_json::{Value, json};

use super::limits::spent_window_reset;
use super::protocol::{
    is_invalid_encrypted_content, is_unresumable_error_value, parse_async_questions,
};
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
    pub(super) async_questions: Option<Vec<Question>>,
}

/// Maps turn notifications to events. It tolerates a `completed` without a
/// `started`, and ignores other threads: Codex sub-agents share this stdio.
/// The run ends only on `turn/completed` for its own turn id.
#[derive(Default)]
pub(super) struct TurnMapper {
    session: String,
    pub(super) open: HashMap<String, ItemKind>,
    delivered_text: HashMap<String, bool>,
    pub(super) file_paths: HashMap<String, Vec<String>>,
    dynamic_tools: HashMap<String, bool>,
    last_error: Option<String>,
    limit_reset: Option<i64>,
    turn: Option<String>,
    compacted_emitted: bool,
    resumed: bool,
    last_error_unresumable: bool,
}

impl TurnMapper {
    pub(super) fn new(session: String) -> Self {
        Self {
            session,
            ..Self::default()
        }
    }

    pub(super) fn with_resumed(mut self, resumed: bool) -> Self {
        self.resumed = resumed;
        self
    }

    pub(super) fn set_turn(&mut self, id: &str) {
        self.turn = Some(id.to_owned());
    }

    pub(super) fn has_persistent_tools(&self) -> bool {
        self.dynamic_tools.values().any(|persistent| *persistent)
    }

    pub(super) fn terminalize_turn_tools(&mut self, include_persistent: bool) -> Vec<EngineEvent> {
        let mut ids: Vec<String> = self
            .dynamic_tools
            .iter()
            .filter(|(_, persistent)| include_persistent || !**persistent)
            .map(|(id, _)| id.clone())
            .collect();
        ids.sort();
        let mut events = Vec::new();
        for id in ids {
            self.dynamic_tools.remove(&id);
            if self.open.remove(&id).is_some() {
                events.push(custom(
                    "tool.outcome",
                    json!({ "toolCallId": id, "outcome": "cancelled" }),
                ));
                events.push(tool_end(&id));
            }
        }
        events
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
                    self.item_completed(item, &mut step);
                }
            }
            "item/agentMessage/delta" => {
                self.open_text(&item_id, ItemKind::Message, &mut step.events);
                self.delivered_text.insert(item_id.clone(), true);
                step.events.push(msg_delta(&item_id, delta));
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                self.open_text(&item_id, ItemKind::Reasoning, &mut step.events);
                step.events.push(
                    AgUiEvent::ReasoningMessageContent {
                        message_id: item_id,
                        delta,
                    }
                    .into(),
                );
            }
            "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
                step.events.push(custom(
                    "tool.output",
                    json!({ "toolCallId": item_id, "delta": delta }),
                ))
            }
            "turn/diff/updated" => {
                let diff = text(params, "diff").unwrap_or_default();
                let mut content = diff_activity(&diff);
                content["diff"] = json!(diff);
                step.events.push(snapshot(
                    format!("diff-{}", params_turn(params)),
                    "diff",
                    content,
                ));
            }
            "turn/plan/updated" => step.events.push(snapshot(
                format!("plan-{}", params_turn(params)),
                "plan",
                plan_content(params),
            )),
            "error" => self.on_error(params, &mut step.events),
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
            "thread/goal/updated" => step
                .events
                .push(EngineEvent::Goal(params.get("goal").map(parse_goal))),
            "thread/goal/cleared" => step.events.push(EngineEvent::Goal(None)),
            "thread/compacted" => {
                if !self.compacted_emitted {
                    self.compacted_emitted = true;
                    step.events
                        .push(custom("context.compacted", json!({ "trigger": "manual" })));
                }
            }
            "warning" => step.events.push(custom(
                "engine.warning",
                json!({ "message": text(params, "message") }),
            )),
            "turn/completed" => {
                let turn = params.get("turn").cloned().unwrap_or(Value::Null);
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
                step.outcome = Some(self.turn_outcome(&turn));
            }
            _ => tracing::trace!(%method, "ignored Codex notification"),
        }
        let theirs = params.get("turnId").and_then(Value::as_str);
        if method != "turn/completed"
            && let (Some(ours), Some(theirs)) = (self.turn.as_deref(), theirs)
            && theirs != ours
        {
            step.async_questions = None;
            for event in &mut step.events {
                if matches!(event, EngineEvent::Agui(_) | EngineEvent::Item(_)) {
                    let inner = std::mem::replace(event, EngineEvent::Files(Vec::new()));
                    *event = EngineEvent::Leftover(Box::new(inner));
                }
            }
        }
        step
    }

    fn on_error(&mut self, params: &Value, events: &mut Vec<EngineEvent>) {
        let message = params
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("Codex reported an error.")
            .to_owned();
        if params.get("willRetry").and_then(Value::as_bool) == Some(true) {
            events.push(custom(
                "engine.retrying",
                json!({ "message": diagnostics::outward(&message) }),
            ));
            return;
        }
        let limited = params
            .pointer("/error/codexErrorInfo")
            .is_some_and(|info| info.to_string().contains("usageLimitExceeded"));
        if limited {
            let said = params.pointer("/error/resetsAt").and_then(Value::as_i64);
            events.push(EngineEvent::Limited {
                resets_at: said.or(self.limit_reset),
            });
        }
        if params.get("error").is_some_and(is_unresumable_error_value) {
            self.last_error_unresumable = true;
        }
        self.last_error = Some(message);
    }

    fn turn_outcome(&mut self, turn: &Value) -> EngineOutcome {
        match turn.get("status").and_then(Value::as_str) {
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
        }
    }

    fn open_text(&mut self, id: &str, kind: ItemKind, events: &mut Vec<EngineEvent>) {
        if self.open.insert(id.to_owned(), kind).is_none() {
            let event = match kind {
                ItemKind::Message => AgUiEvent::TextMessageStart {
                    message_id: id.to_owned(),
                    role: "assistant".into(),
                },
                ItemKind::Reasoning => AgUiEvent::ReasoningMessageStart {
                    message_id: id.to_owned(),
                    role: "reasoning".into(),
                },
                ItemKind::Tool => return,
            };
            events.push(event.into());
        }
    }

    fn open_tool(&mut self, id: &str, name: String, args: Value, events: &mut Vec<EngineEvent>) {
        if self.open.insert(id.to_owned(), ItemKind::Tool).is_none() {
            events.extend([
                AgUiEvent::ToolCallStart {
                    tool_call_id: id.into(),
                    tool_call_name: name,
                }
                .into(),
                AgUiEvent::ToolCallArgs {
                    tool_call_id: id.into(),
                    delta: args.to_string(),
                }
                .into(),
            ]);
        }
    }

    fn item_started(&mut self, item: &Value, events: &mut Vec<EngineEvent>) {
        if item.get("type").and_then(Value::as_str) == Some("contextCompaction") {
            self.compacted_emitted = false;
            events.push(custom("context.compacting", json!({ "trigger": "auto" })));
            return;
        }
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            return;
        };
        match item.get("type").and_then(Value::as_str) {
            Some("agentMessage") => self.open_text(id, ItemKind::Message, events),
            Some("reasoning") => self.open_text(id, ItemKind::Reasoning, events),
            Some("collabAgentToolCall" | "subAgentActivity") => {
                events.push(codex_subagent_activity(id, item));
            }
            Some(kind) => {
                if let Some((name, args)) = tool_shape(kind, item) {
                    if kind == "fileChange" {
                        self.file_paths.insert(id.to_owned(), change_paths(item));
                    } else if kind == "dynamicToolCall" {
                        let persistent = item
                            .pointer("/arguments/persistent")
                            .and_then(Value::as_bool)
                            == Some(true);
                        self.dynamic_tools.insert(id.to_owned(), persistent);
                    }
                    self.open_tool(id, name, args, events);
                }
            }
            None => {}
        }
    }

    fn item_completed(&mut self, item: &Value, step: &mut Step) {
        let events = &mut step.events;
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
                // Current ContextCompaction items carry only id/type; omit absent summary, never null.
                let mut payload = serde_json::Map::new();
                payload.insert("trigger".into(), json!("auto"));
                if let Some(summary) = text(item, "summary").or_else(|| text(item, "text")) {
                    payload.insert("summary".into(), json!(summary));
                }
                events.push(custom("context.compacted", Value::Object(payload)));
            }
            return;
        }
        let Some(id) = id else {
            return;
        };
        self.dynamic_tools.remove(id);
        if kind == "fileChange" {
            events.push(EngineEvent::Files(change_paths(item)));
        } else if kind == "imageGeneration"
            && item.get("status").and_then(Value::as_str) == Some("completed")
            && item.get("failure").is_none_or(Value::is_null)
            && let Some(saved_path) = non_empty_str(item.get("savedPath"))
        {
            events.push(EngineEvent::Files(vec![saved_path.to_owned()]));
        }
        if let Some(code) = exit_code {
            events.push(custom(
                "tool.finished",
                json!({ "toolCallId": id, "exitCode": code }),
            ));
        }
        match item.get("type").and_then(Value::as_str) {
            Some("agentMessage") => self.complete_agent_message(id, item, step),
            Some("plan") => events.extend(proposed_plan_events(
                id,
                &text(item, "text").unwrap_or_default(),
            )),
            Some("reasoning") => {
                if self.open.remove(id).is_some() {
                    events.push(
                        AgUiEvent::ReasoningMessageEnd {
                            message_id: id.into(),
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
                    events.push(custom(
                        "tool.outcome",
                        json!({ "toolCallId": id, "outcome": outcome }),
                    ));
                }
                self.open.remove(id);
                self.file_paths.remove(id);
                events.extend([
                    tool_end(id),
                    AgUiEvent::ToolCallResult {
                        message_id: new_id(),
                        tool_call_id: id.into(),
                        content: tool_output(item),
                        role: Some("tool".into()),
                    }
                    .into(),
                ]);
            }
            None => {}
        }
    }

    fn complete_agent_message(&mut self, id: &str, item: &Value, step: &mut Step) {
        let events = &mut step.events;
        if item.get("delivery").and_then(Value::as_str) == Some("async")
            && let Some(questions) = parse_async_questions(item)
        {
            let msg = non_empty_str(item.get("text"));
            let duplicate = msg.is_none_or(|t| questions.iter().any(|q| q.question.trim() == t));
            if self.open.remove(id).is_some() {
                events.push(msg_end(id));
            } else if !duplicate && let Some(delta) = msg {
                self.open_text(id, ItemKind::Message, events);
                events.extend([msg_delta(id, delta.to_owned()), msg_end(id)]);
                self.open.remove(id);
            }
            step.async_questions = Some(questions);
            return;
        }
        self.open_text(id, ItemKind::Message, events);
        if !self.delivered_text.contains_key(id) {
            events.push(msg_delta(id, text(item, "text").unwrap_or_default()));
        }
        self.open.remove(id);
        events.push(msg_end(id));
    }

    pub(super) fn close_open(&mut self) -> Vec<EngineEvent> {
        self.dynamic_tools.clear();
        self.open
            .drain()
            .map(|(id, kind)| match kind {
                ItemKind::Message => msg_end(&id),
                ItemKind::Reasoning => AgUiEvent::ReasoningMessageEnd { message_id: id }.into(),
                ItemKind::Tool => tool_end(&id),
            })
            .collect()
    }
}

fn msg_delta(id: &str, delta: String) -> EngineEvent {
    AgUiEvent::TextMessageContent {
        message_id: id.to_owned(),
        delta,
    }
    .into()
}

fn msg_end(id: &str) -> EngineEvent {
    AgUiEvent::TextMessageEnd {
        message_id: id.to_owned(),
    }
    .into()
}

fn tool_end(id: &str) -> EngineEvent {
    AgUiEvent::ToolCallEnd {
        tool_call_id: id.to_owned(),
    }
    .into()
}

fn custom(name: &str, value: Value) -> EngineEvent {
    AgUiEvent::Custom {
        name: name.into(),
        value,
    }
    .into()
}

fn snapshot(message_id: String, activity_type: &str, content: Value) -> EngineEvent {
    AgUiEvent::ActivitySnapshot {
        message_id,
        activity_type: activity_type.into(),
        content,
        replace: Some(true),
    }
    .into()
}

fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn first_non_empty<'a>(item: &'a Value, ptrs: &[&str]) -> Option<&'a str> {
    ptrs.iter().find_map(|p| non_empty_str(item.pointer(p)))
}

fn codex_subagent_activity(id: &str, item: &Value) -> EngineEvent {
    let status = item
        .get("status")
        .filter(|v| !v.is_null())
        .or_else(|| {
            (item.get("type").and_then(Value::as_str) == Some("subAgentActivity"))
                .then(|| item.get("kind"))
                .flatten()
        })
        .cloned()
        .unwrap_or(Value::Null);
    let mut payload = json!({
        "id": id, "kind": item.get("type"), "tool": item.get("tool"),
        "status": status, "agentPath": item.get("agentPath"),
    });
    if let Some(obj) = payload.as_object_mut() {
        for (key, ptrs) in [
            ("model", &["/model", "/arguments/model", "/agent/model"][..]),
            (
                "effort",
                &[
                    "/effort",
                    "/reasoningEffort",
                    "/reasoning_effort",
                    "/arguments/reasoning_effort",
                    "/arguments/effort",
                ][..],
            ),
            ("agentThreadId", &["/agentThreadId"][..]),
        ] {
            if let Some(val) = first_non_empty(item, ptrs) {
                obj.insert(key.into(), json!(val));
            }
        }
    }
    custom("subagent.activity", payload)
}

pub(super) fn parse_goal(goal: &Value) -> ThreadGoal {
    let n = |key: &str| goal.get(key).and_then(Value::as_u64);
    let status = text(goal, "status").unwrap_or_default();
    ThreadGoal {
        objective: text(goal, "objective").unwrap_or_default(),
        status: match status.as_str() {
            "usageLimited" => "usage_limited".to_owned(),
            "budgetLimited" => "budget_limited".to_owned(),
            _ => status,
        },
        tokens_used: n("tokensUsed"),
        token_budget: n("tokenBudget"),
        seconds_used: n("timeUsedSeconds"),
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
            "command".into(),
            json!({ "command": item.get("command"), "cwd": item.get("cwd") }),
        )),
        "fileChange" => Some(("file_change".into(), json!({ "paths": change_paths(item) }))),
        "mcpToolCall" => Some((
            format!(
                "{}.{}",
                text(item, "server").unwrap_or_default(),
                text(item, "tool").unwrap_or_default()
            ),
            item.get("arguments").cloned().unwrap_or(Value::Null),
        )),
        "dynamicToolCall" => Some((
            text(item, "tool").unwrap_or_else(|| "tool".into()),
            item.get("arguments").cloned().unwrap_or(Value::Null),
        )),
        "webSearch" => Some(("web_search".into(), json!({ "query": item.get("query") }))),
        "imageView" => Some(("image_view".into(), json!({ "path": item.get("path") }))),
        "imageGeneration" => Some((
            "image_generation".into(),
            json!({
                "prompt": item.get("revisedPrompt"),
                "transparent_background": item.get("transparentBackground"),
            }),
        )),
        _ => None,
    }
}

fn change_paths(item: &Value) -> Vec<String> {
    item.get("changes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|change| text(change, "path"))
        .collect()
}

fn tool_output(item: &Value) -> String {
    ["aggregatedOutput", "error"]
        .into_iter()
        .find_map(|key| item.get(key).filter(|v| !v.is_null()))
        .or_else(|| item.get("result").filter(|v| !v.is_null()))
        .map_or_else(
            || text(item, "status").unwrap_or_default(),
            |v| v.as_str().map_or_else(|| v.to_string(), str::to_owned),
        )
}
