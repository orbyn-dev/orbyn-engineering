use std::collections::{HashMap, HashSet};

use orbyn_contracts::{AgUiEvent, ThreadUsage};
use serde_json::{Value, json};

use crate::agents::driver::EngineEvent;
use crate::util::new_id;

#[derive(Clone, Default)]
struct AcpSubagent {
    tool: String,
    agent_path: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    transcript_path: Option<String>,
}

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
    /// Last `rawInput` emitted per open `toolCallId`, so a deferred or richer
    /// `rawInput` on `tool_call_update` replaces an initial placeholder without
    /// duplicating identical payloads or downgrading to a strict subset.
    tool_args: HashMap<String, Value>,
    /// Active native ACP subagent tool calls keyed by `toolCallId`.
    subagents: HashMap<String, AcpSubagent>,
    /// Open `swarm` tool calls awaiting deferred `action: "add"` metadata/input.
    swarm_candidates: HashMap<String, String>,
    /// Text already shown for each version 2 `messageId`, so a whole-message
    /// update adds only what a chunk or an earlier update has not.
    shown: HashMap<String, String>,
    /// True once a live `usage_update` (or Kiro `context_usage`) arrived during the run.
    pub(crate) saw_usage_update: bool,
    saw_billable_usage: bool,
    /// Accumulated `compaction_summary_chunk` deltas keyed by `compactionId`.
    compaction_summaries: HashMap<String, String>,
    /// True once `context.compacted` was emitted for the current compaction.
    compacted_emitted: bool,
    /// Non-empty `compactionId`s that already emitted `context.compacted`.
    compacted_ids: HashSet<String>,
    /// Prompt/run-end usage fallback, emitted in `close` only if no live `usage_update` arrived.
    result_usage: Option<Value>,
}

impl UpdateMapper {
    pub(crate) fn historical() -> Self {
        Self {
            historical_id: Some(0),
            ..Self::default()
        }
    }

    pub(crate) fn note_result_usage(&mut self, usage: Option<&Value>) {
        if !self.saw_billable_usage
            && let Some(usage) = usage
        {
            self.result_usage = Some(usage.clone());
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
                let title = field(update, "title");
                self.tools.insert(id.clone());
                events.push(
                    AgUiEvent::ToolCallStart {
                        tool_call_id: id.clone(),
                        tool_call_name: title.clone(),
                    }
                    .into(),
                );
                if let Some(input) =
                    super::antigravity::tool_raw_input(update).filter(|v| has_non_empty_input(v))
                {
                    let delta = input.to_string();
                    self.tool_args.insert(id.clone(), input.into_owned());
                    events.push(
                        AgUiEvent::ToolCallArgs {
                            tool_call_id: id.clone(),
                            delta,
                        }
                        .into(),
                    );
                }
                if let Some(sub) = acp_subagent_start(&title, update) {
                    let event = acp_subagent_event(&id, &sub, "running", update);
                    self.subagents.insert(id, sub);
                    events.push(event);
                } else if super::antigravity::is_swarm_candidate(&title, update) {
                    self.swarm_candidates.insert(id, title);
                }
            }
            Some("tool_call_update") => {
                let id = field(update, "toolCallId");
                if self.tools.contains(&id)
                    && let Some(input) = super::antigravity::tool_raw_input(update)
                        .filter(|v| has_non_empty_input(v))
                {
                    let should_emit = self
                        .tool_args
                        .get(&id)
                        .is_none_or(|prev| is_richer_input(prev, input.as_ref()));
                    if should_emit {
                        let delta = input.to_string();
                        self.tool_args.insert(id.clone(), input.into_owned());
                        events.push(
                            AgUiEvent::ToolCallArgs {
                                tool_call_id: id.clone(),
                                delta,
                            }
                            .into(),
                        );
                    }
                }
                let status = update.get("status").and_then(Value::as_str);
                let terminal = matches!(status, Some("completed" | "failed" | "cancelled"));
                if let Some(sub) = self.subagents.get_mut(&id) {
                    let changed = merge_acp_subagent(sub, update);
                    let has_meta_count = acp_subagent_tool_count(update).is_some();
                    if !terminal && (changed || has_meta_count) {
                        let live_status = status.unwrap_or("running");
                        events.push(acp_subagent_event(&id, sub, live_status, update));
                    }
                } else if let Some(cand_title) = self.swarm_candidates.get(&id).cloned()
                    && let Some(sub) = acp_subagent_start(&cand_title, update)
                {
                    self.swarm_candidates.remove(&id);
                    if !terminal {
                        events.push(acp_subagent_event(
                            &id,
                            &sub,
                            status.unwrap_or("running"),
                            update,
                        ));
                    }
                    self.subagents.insert(id.clone(), sub);
                }
                if terminal && self.tools.remove(&id) {
                    self.tool_args.remove(&id);
                    self.swarm_candidates.remove(&id);
                    let finished_sub = self.subagents.remove(&id);
                    events.push(
                        AgUiEvent::ToolCallEnd {
                            tool_call_id: id.clone(),
                        }
                        .into(),
                    );
                    let exit_code = if matches!(status, Some("completed" | "failed")) {
                        tool_exit_code(update)
                    } else {
                        None
                    };
                    if let Some(code) = exit_code {
                        events.push(
                            AgUiEvent::Custom {
                                name: "tool.finished".into(),
                                value: json!({ "toolCallId": id, "exitCode": code }),
                            }
                            .into(),
                        );
                    }
                    if let Some(outcome) = match status {
                        Some("completed") if exit_code.is_some_and(|code| code != 0) => {
                            Some("failure")
                        }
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
                            tool_call_id: id.clone(),
                            content: tool_output(update),
                            role: Some("tool".into()),
                        }
                        .into(),
                    );
                    if let Some(sub) = finished_sub {
                        events.push(acp_subagent_event(
                            &id,
                            &sub,
                            status.unwrap_or("completed"),
                            update,
                        ));
                    }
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
            Some("usage_update") => {
                self.saw_usage_update = true;
                self.saw_billable_usage |=
                    crate::agents::usage::provider_usage::has_billable_tokens(update);
                events.push(EngineEvent::Usage(ThreadUsage {
                    total_tokens: update.get("used").and_then(Value::as_u64),
                    context_window: update.get("size").and_then(Value::as_u64),
                    raw: update.clone(),
                }));
            }
            Some("compaction_summary_chunk") => {
                let id = update
                    .get("compactionId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let chunk = compaction_chunk_text(update);
                if !chunk.is_empty() {
                    self.compaction_summaries
                        .entry(id.to_owned())
                        .or_default()
                        .push_str(&chunk);
                }
            }
            Some("compaction_update") => self.map_compaction_update(update, &mut events),
            Some("session_info_update") => self.map_session_info_update(update, &mut events),
            _ => {}
        }
        events
    }

    fn map_compaction_update(&mut self, update: &Value, events: &mut Vec<EngineEvent>) {
        let id = update
            .get("compactionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let status = update.get("status").and_then(Value::as_str);
        let trigger = compaction_trigger(update).unwrap_or("auto");
        let before_tokens = update
            .get("beforeTokens")
            .or_else(|| update.get("before_tokens"))
            .and_then(Value::as_u64);
        let after_tokens = update
            .get("afterTokens")
            .or_else(|| update.get("after_tokens"))
            .and_then(Value::as_u64);
        match status {
            Some("pending" | "in_progress" | "running") => {
                self.compacted_emitted = false;
                let mut payload = serde_json::Map::new();
                payload.insert("trigger".into(), json!(trigger));
                if !id.is_empty() {
                    payload.insert("compactionId".into(), json!(id));
                }
                if let Some(before) = before_tokens {
                    payload.insert("beforeTokens".into(), json!(before));
                }
                events.push(
                    AgUiEvent::Custom {
                        name: "context.compacting".into(),
                        value: Value::Object(payload),
                    }
                    .into(),
                );
            }
            Some("completed") => {
                let accumulated = self
                    .compaction_summaries
                    .remove(id)
                    .filter(|s| !s.is_empty());
                let summary = compaction_summary(update).or(accumulated);
                let duplicate = if id.is_empty() {
                    self.compacted_emitted
                } else {
                    !self.compacted_ids.insert(id.to_owned())
                };
                if duplicate {
                    return;
                }
                self.compacted_emitted = true;
                let mut payload = serde_json::Map::new();
                payload.insert("trigger".into(), json!(trigger));
                if !id.is_empty() {
                    payload.insert("compactionId".into(), json!(id));
                }
                if let Some(before) = before_tokens {
                    payload.insert("beforeTokens".into(), json!(before));
                }
                if let Some(after) = after_tokens {
                    payload.insert("afterTokens".into(), json!(after));
                }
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
            Some("failed" | "cancelled") => {
                self.compaction_summaries.remove(id);
                let cancelled = status == Some("cancelled");
                let message = update
                    .get("error")
                    .and_then(|err| {
                        err.as_str()
                            .or_else(|| err.get("message").and_then(Value::as_str))
                    })
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(if cancelled {
                        "Context compaction was cancelled."
                    } else {
                        "Context compaction failed."
                    });
                let mut payload = serde_json::Map::new();
                payload.insert("trigger".into(), json!(trigger));
                payload.insert("cancelled".into(), json!(cancelled));
                payload.insert("message".into(), json!(message));
                if !id.is_empty() {
                    payload.insert("compactionId".into(), json!(id));
                }
                events.push(
                    AgUiEvent::Custom {
                        name: "context.compaction_failed".into(),
                        value: Value::Object(payload),
                    }
                    .into(),
                );
            }
            _ => {}
        }
    }

    fn map_session_info_update(&mut self, update: &Value, events: &mut Vec<EngineEvent>) {
        let Some(kiro) = update.pointer("/_meta/kiro") else {
            return;
        };
        match kiro.get("kind").and_then(Value::as_str) {
            Some("summarization_completed") => {
                let trigger = compaction_trigger(update)
                    .or_else(|| kiro.get("trigger").and_then(Value::as_str))
                    .unwrap_or("auto");
                let status = kiro
                    .pointer("/summarization/status")
                    .and_then(Value::as_str);
                if matches!(status, Some("failed" | "cancelled")) {
                    let cancelled = status == Some("cancelled");
                    let message = kiro
                        .pointer("/summarization/error")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(if cancelled {
                            "Context compaction was cancelled."
                        } else {
                            "Context compaction failed."
                        });
                    events.push(
                        AgUiEvent::Custom {
                            name: "context.compaction_failed".into(),
                            value: json!({
                                "trigger": trigger,
                                "cancelled": cancelled,
                                "message": message,
                            }),
                        }
                        .into(),
                    );
                    return;
                }
                if self.compacted_emitted {
                    return;
                }
                self.compacted_emitted = true;
                let summary = kiro
                    .get("conversationSummary")
                    .or_else(|| kiro.pointer("/summarization/summary/conversationSummary"))
                    .and_then(Value::as_str)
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
            Some("context_usage") => {
                if let Some(usage) = kiro_context_usage(kiro, update) {
                    self.saw_usage_update = true;
                    events.push(EngineEvent::Usage(usage));
                }
            }
            _ => {}
        }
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
        self.tool_args.clear();
        self.subagents.clear();
        for id in self.tools.drain() {
            events.push(AgUiEvent::ToolCallEnd { tool_call_id: id }.into());
        }
        if !self.saw_billable_usage
            && let Some(usage) = self.result_usage.take()
            && let Some(parsed) = acp_result_usage(&usage)
        {
            events.push(EngineEvent::Usage(parsed));
        }
        events
    }
}

fn has_non_empty_input(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Object(map) => !map.is_empty(),
        Value::String(text) => !text.trim().is_empty(),
        _ => true,
    }
}

fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn first_str_in(sources: &[Option<&Value>], keys: &[&str]) -> Option<String> {
    for source in sources.iter().flatten() {
        for key in keys {
            if let Some(value) = non_empty_str(source.get(*key)) {
                return Some(value.to_owned());
            }
        }
    }
    None
}

fn merge_acp_subagent(sub: &mut AcpSubagent, update: &Value) -> bool {
    let raw_input = update.get("rawInput");
    let meta = update.get("_meta");
    let sources = [raw_input, meta];
    let mut changed = false;
    if let Some(agent_path) = first_str_in(
        &sources,
        &[
            "subagent_type",
            "agent",
            "agent_name",
            "agentName",
            "agentPath",
            "subagent",
            "name",
            "description",
        ],
    ) && sub.agent_path.as_deref() != Some(agent_path.as_str())
    {
        sub.agent_path = Some(agent_path);
        changed = true;
    }
    if let Some(model) = first_str_in(
        &sources,
        &[
            "model",
            "subagent_model",
            "subagentModel",
            "model_id",
            "modelId",
        ],
    ) && sub.model.as_deref() != Some(model.as_str())
    {
        sub.model = Some(model);
        changed = true;
    }
    if let Some(effort) = first_str_in(&sources, &["effort", "reasoningEffort", "reasoning_effort"])
        && sub.effort.as_deref() != Some(effort.as_str())
    {
        sub.effort = Some(effort);
        changed = true;
    }
    if let Some(transcript) = first_str_in(
        &sources,
        &["transcriptPath", "transcript_path", "sessionPath"],
    ) && sub.transcript_path.as_deref() != Some(transcript.as_str())
    {
        sub.transcript_path = Some(transcript);
        changed = true;
    }
    if super::antigravity::merge_subagent_output(&mut sub.model, &mut sub.transcript_path, update) {
        changed = true;
    }
    changed
}

fn acp_subagent_start(title: &str, update: &Value) -> Option<AcpSubagent> {
    let tool = super::antigravity::subagent_tool_name(title, update)?;
    let mut sub = AcpSubagent {
        tool,
        ..AcpSubagent::default()
    };
    merge_acp_subagent(&mut sub, update);
    Some(sub)
}

fn acp_subagent_tool_count(update: &Value) -> Option<u64> {
    update
        .pointer("/_meta/toolCount")
        .or_else(|| update.pointer("/_meta/tool_count"))
        .and_then(Value::as_u64)
}

fn acp_subagent_event(id: &str, sub: &AcpSubagent, status: &str, update: &Value) -> EngineEvent {
    let mut payload = serde_json::Map::new();
    payload.insert("id".into(), json!(id));
    payload.insert("parentToolCallId".into(), json!(id));
    payload.insert("tool".into(), json!(sub.tool));
    payload.insert("status".into(), json!(status));
    if let Some(agent_path) = &sub.agent_path {
        payload.insert("agentPath".into(), json!(agent_path));
    }
    if let Some(model) = &sub.model {
        payload.insert("model".into(), json!(model));
    }
    if let Some(effort) = &sub.effort {
        payload.insert("effort".into(), json!(effort));
    }
    if let Some(transcript_path) = &sub.transcript_path {
        payload.insert("transcriptPath".into(), json!(transcript_path));
    }
    if let Some(tool_count) = acp_subagent_tool_count(update) {
        payload.insert("toolCount".into(), json!(tool_count));
    }
    AgUiEvent::Custom {
        name: "subagent.activity".into(),
        value: Value::Object(payload),
    }
    .into()
}

/// True when `next` adds new information beyond `prev`, avoiding duplicate emits
/// for unchanged `rawInput` or downgrades to a strict subset of already-emitted keys.
fn is_richer_input(prev: &Value, next: &Value) -> bool {
    if prev == next {
        return false;
    }
    match (prev, next) {
        (Value::Object(prev_map), Value::Object(next_map)) => !next_map
            .iter()
            .all(|(k, v)| prev_map.get(k).is_some_and(|pv| pv == v)),
        _ => true,
    }
}

const RAW_OUTPUT_PAYLOAD_KEYS: &[&str] = &[
    "output", "stdout", "stderr", "content", "text", "result", "message",
];

const RAW_OUTPUT_META_KEYS: &[&str] = &[
    "metadata",
    "exit",
    "exitCode",
    "exit_code",
    "status",
    "truncated",
    "matches",
    "duration",
    "durationMs",
    "duration_ms",
];

fn is_non_empty_value(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        _ => true,
    }
}

fn is_metadata_only_raw_output(map: &serde_json::Map<String, Value>) -> bool {
    if map.is_empty() {
        return true;
    }
    let has_payload = RAW_OUTPUT_PAYLOAD_KEYS
        .iter()
        .any(|key| map.get(*key).is_some_and(is_non_empty_value));
    if has_payload {
        return false;
    }
    map.contains_key("metadata")
        || map
            .keys()
            .all(|key| RAW_OUTPUT_META_KEYS.contains(&key.as_str()))
}

fn tool_exit_code(update: &Value) -> Option<i64> {
    let raw = update.get("rawOutput")?;
    raw.pointer("/metadata/exit")
        .or_else(|| raw.pointer("/metadata/exitCode"))
        .or_else(|| raw.pointer("/metadata/exit_code"))
        .or_else(|| raw.get("exitCode"))
        .or_else(|| raw.get("exit_code"))
        .or_else(|| raw.get("exit"))
        .and_then(Value::as_i64)
}

fn content_output(update: &Value) -> String {
    let Some(content) = update.get("content") else {
        return String::new();
    };
    if let Some(parts) = content.as_array() {
        return parts
            .iter()
            .filter_map(content_block_text)
            .collect::<Vec<_>>()
            .join("\n");
    }
    content_block_text(content).unwrap_or_default().to_owned()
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
        match output {
            Value::Null => {}
            Value::String(text) if !text.is_empty() => return text.clone(),
            Value::String(_) => {}
            Value::Array(items) if items.is_empty() => {}
            Value::Object(map) if is_metadata_only_raw_output(map) => {}
            other => return other.to_string(),
        }
    }
    content_output(update)
}

fn compaction_trigger(update: &Value) -> Option<&str> {
    update
        .get("trigger")
        .or_else(|| update.pointer("/_meta/trigger"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn content_block_text(block: &Value) -> Option<&str> {
    block
        .as_str()
        .or_else(|| block.get("text").and_then(Value::as_str))
        .or_else(|| block.pointer("/content/text").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
}

fn compaction_chunk_text(update: &Value) -> String {
    if let Some(content) = update.get("content") {
        if let Some(text) = content_block_text(content) {
            return text.to_owned();
        }
        if let Some(blocks) = content.as_array() {
            return blocks
                .iter()
                .filter_map(content_block_text)
                .collect::<Vec<_>>()
                .join("");
        }
    }
    update
        .get("delta")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn compaction_summary(update: &Value) -> Option<String> {
    let raw = update.get("summary")?;
    if let Some(text) = raw.as_str() {
        let trimmed = text.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    if let Some(blocks) = raw.as_array() {
        let joined = blocks
            .iter()
            .filter_map(content_block_text)
            .collect::<Vec<_>>()
            .join("\n");
        let trimmed = joined.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    None
}

fn kiro_context_usage(kiro: &Value, raw_update: &Value) -> Option<ThreadUsage> {
    let direct_total = kiro
        .pointer("/contextUsage/usedTokens")
        .or_else(|| kiro.pointer("/contextUsage/totalTokens"))
        .or_else(|| kiro.pointer("/contextUsage/tokens"))
        .or_else(|| kiro.get("usedTokens"))
        .or_else(|| kiro.get("totalTokens"))
        .or_else(|| kiro.get("tokens"))
        .and_then(Value::as_u64);
    let breakdown_total = if direct_total.is_some() {
        None
    } else if let Some(breakdown) = kiro.get("breakdown").and_then(Value::as_object) {
        let mut saw_numeric = false;
        let mut sum = 0u64;
        for entry in breakdown.values() {
            if let Some(tokens) = entry.get("tokens").and_then(Value::as_u64) {
                saw_numeric = true;
                sum = sum.saturating_add(tokens);
            }
        }
        (saw_numeric && sum > 0).then_some(sum)
    } else {
        None
    };
    let total_tokens = direct_total.or(breakdown_total);
    let context_window = kiro
        .pointer("/contextUsage/contextWindow")
        .or_else(|| kiro.pointer("/contextUsage/maxTokens"))
        .or_else(|| kiro.get("contextWindow"))
        .or_else(|| kiro.get("maxTokens"))
        .and_then(Value::as_u64)
        .filter(|&w| w > 0);
    if total_tokens.is_none() && context_window.is_none() {
        return None;
    }
    Some(ThreadUsage {
        total_tokens,
        context_window,
        raw: raw_update.clone(),
    })
}

fn acp_result_usage(usage: &Value) -> Option<ThreadUsage> {
    let in_t = usage
        .get("inputTokens")
        .or_else(|| usage.get("input_tokens"))
        .and_then(Value::as_u64);
    let out_t = usage
        .get("outputTokens")
        .or_else(|| usage.get("output_tokens"))
        .and_then(Value::as_u64);
    let total_tokens = usage
        .get("totalTokens")
        .or_else(|| usage.get("total_tokens"))
        .or_else(|| usage.get("tokens"))
        .and_then(Value::as_u64)
        .or_else(|| match (in_t, out_t) {
            (Some(i), Some(o)) => Some(i.saturating_add(o)),
            (Some(i), None) => Some(i),
            (None, Some(o)) => Some(o),
            (None, None) => None,
        });
    let context_window = usage
        .get("contextWindow")
        .or_else(|| usage.get("context_window"))
        .or_else(|| usage.get("maxTokens"))
        .and_then(Value::as_u64)
        .filter(|&w| w > 0);
    if !total_tokens.is_some_and(|t| t > 0) && context_window.is_none() {
        return None;
    }
    Some(ThreadUsage {
        total_tokens,
        context_window,
        raw: usage.clone(),
    })
}
