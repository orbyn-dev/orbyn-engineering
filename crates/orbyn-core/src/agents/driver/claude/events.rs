use std::collections::{HashMap, HashSet};

use orbyn_contracts::{AgUiEvent, ThreadUsage};
use serde_json::{Value, json};

use super::mcp::init_tools;
use super::plan::{
    TaskStep, created_from_text, task_content, task_result, task_status, todo_content,
};
use super::protocol::NO_SESSION;
use super::workflows::Workflows;
use crate::agents::driver::{EngineEvent, EngineOutcome, ItemRecord, proposed_plan_events};
use crate::util::new_id;

#[derive(Clone)]
pub(super) enum Block {
    Text(String),
    Reasoning(String),
    Tool(String),
}

/// Maps Claude stream-json frames to events. Text and tool input come from the
/// `stream_event` partials; `assistant` frames only fill in when partials were absent.
#[derive(Default)]
pub(super) struct StreamMapper {
    pub(super) blocks: Vec<(u64, Block)>,
    pub(super) saw_partials: bool,
    pub(super) outcome: Option<EngineOutcome>,
    /// Plan tools already shown, since Claude can repeat a block across frames.
    pub(super) plans_seen: HashSet<String>,
    /// Files each open write tool named, until its result arrives.
    pub(super) writing: HashMap<String, Vec<String>>,
    /// Claude's modern task list, kept in the order it was reported.
    pub(super) tasks: Vec<TaskStep>,
    /// Task tool calls held until their result reports the new state.
    pub(super) task_calls: HashMap<String, (String, Value)>,
    /// Background workflows this run launched that still run.
    pub(super) workflows: Workflows,
    /// A finished turn's outcome, held while a workflow it launched still runs.
    pub(super) held: Option<EngineOutcome>,
    /// A follow-up turn started after the outcome was held.
    pub(super) resumed: bool,
    /// Background work the CLI runs for this session, by task id, with its type.
    pub(super) background: HashMap<String, BackgroundTask>,
    /// The id the prompt went in with, until the CLI echoes it back as it takes the prompt up.
    pub(super) awaiting: Option<String>,
    /// A turn the CLI started for its own leftovers is running, before the prompt's turn.
    pub(super) leftover: bool,
    /// A task notification came before the prompt's echo: the turn it starts is not the prompt's, so
    /// what it says is not the engine answering.
    pub(super) notified: bool,
    /// Whether the current turn has compacted at least once.
    pub(super) compacted_this_turn: bool,
    /// Post-compaction token count reported by `compact_boundary`.
    pub(super) post_compact_tokens: Option<u64>,
    /// Latest assistant step token count observed after compaction in this turn.
    pub(super) post_compact_step_tokens: Option<u64>,
}

/// Task types whose work dies with the CLI and finishes with a notification turn, so the run
/// stays open for them. Other background work (a shell, a dev server) may never end.
const HELD_TASKS: &[&str] = &["local_agent"];

#[derive(Clone, Debug)]
pub(super) struct BackgroundTask {
    kind: String,
    description: Option<String>,
}

impl StreamMapper {
    /// A mapper for a run whose prompt went in with `uuid`. The CLI folds queued work (the turn for a
    /// finished background agent) in ahead of the prompt, and echoes the prompt when it reaches it, so
    /// a result that arrives before the echo answers something else.
    pub(super) fn answering(uuid: &str) -> Self {
        Self {
            awaiting: Some(uuid.to_owned()),
            ..Self::default()
        }
    }

    /// Work that would die with the CLI and that the CLI reports back on.
    pub(super) fn holding(&self) -> bool {
        !self.workflows.is_empty()
            || self
                .background
                .values()
                .any(|task| HELD_TASKS.contains(&task.kind.as_str()))
    }

    /// The turn is done and its background work has ended, and no follow-up turn has
    /// started yet.
    pub(super) fn waiting_on_hold(&self) -> bool {
        self.held.is_some() && !self.holding() && !self.resumed
    }

    /// Background work still running as the run ends goes with the CLI; each is said to have stopped,
    /// with `reason` saying why (a cap, a cancel, the engine exiting).
    pub(super) fn end_background(&mut self, reason: &str) -> Vec<EngineEvent> {
        let mut ended: Vec<_> = self.background.drain().collect();
        ended.sort_by(|a, b| a.0.cmp(&b.0));
        ended
            .into_iter()
            // A guard only: `background_started` already skips workflows, which keep their own
            // stopped state and never get a background row.
            .filter(|(_, task)| task.kind != "local_workflow")
            .map(|(id, task)| {
                AgUiEvent::Custom {
                    name: "background.stopped".into(),
                    value: json!({
                        "taskId": id,
                        "taskType": task.kind,
                        "description": task.description,
                        "reason": reason,
                    }),
                }
                .into()
            })
            .collect()
    }

    /// `task_started` for work other than a workflow, which has its own item.
    fn background_started(&mut self, frame: &Value) {
        let (Some(id), Some(kind)) = (text_of(frame, "task_id"), text_of(frame, "task_type"))
        else {
            return;
        };
        if kind == "local_workflow" {
            return;
        }
        // A subagent the model waits on ends with its tool result, not with a notification.
        if frame.get("is_backgrounded").and_then(Value::as_bool) == Some(false) {
            return;
        }
        let description = text_of(frame, "description");
        self.background
            .insert(id, BackgroundTask { kind, description });
    }

    /// A task that ended, by `task_notification` or by `task_updated`.
    fn background_ended(&mut self, frame: &Value) {
        let status = match frame.get("subtype").and_then(Value::as_str) {
            Some("task_notification") => text_of(frame, "status"),
            Some("task_updated") => frame
                .pointer("/patch/status")
                .and_then(Value::as_str)
                .map(str::to_owned),
            _ => None,
        };
        if matches!(
            status.as_deref(),
            Some("completed" | "failed" | "stopped" | "killed")
        ) && let Some(id) = text_of(frame, "task_id")
        {
            self.background.remove(&id);
        }
    }

    pub(super) fn on_frame(&mut self, frame: &Value) -> Vec<EngineEvent> {
        // Subagent traffic carries a parent; the run shows its top-level turn.
        let nested = frame
            .get("parent_tool_use_id")
            .is_some_and(|parent| !parent.is_null());
        let kind = frame.get("type").and_then(Value::as_str);
        let before_prompt = self.awaiting.is_some();
        if self.held.is_some()
            && !nested
            && (matches!(kind, Some("assistant" | "stream_event"))
                || (kind == Some("system")
                    && frame.get("subtype").and_then(Value::as_str) == Some("init")))
        {
            self.resumed = true;
        }
        if self.awaiting.is_some() && !nested {
            if kind == Some("user")
                && frame.get("uuid").and_then(Value::as_str) == self.awaiting.as_deref()
            {
                self.awaiting = None;
                // The echo proves the prompt's turn has begun, so a held leftover result must not end the run.
                if self.held.is_some() {
                    self.resumed = true;
                }
            } else if matches!(kind, Some("assistant" | "stream_event"))
                || (kind == Some("system")
                    && frame.get("subtype").and_then(Value::as_str) == Some("task_notification"))
            {
                // A notification ahead of the prompt starts a turn of its own, which may fail before
                // it streams anything.
                self.leftover = true;
                if kind == Some("system") {
                    self.notified = true;
                }
            }
        }
        let events = match kind {
            Some("control_response") => Workflows::control_response(frame),
            Some("system")
                if matches!(
                    frame.get("subtype").and_then(Value::as_str),
                    Some("task_notification" | "task_updated")
                ) =>
            {
                self.background_ended(frame);
                self.workflows.system(frame)
            }
            Some("system")
                if frame.get("subtype").and_then(Value::as_str) == Some("task_started") =>
            {
                self.background_started(frame);
                Vec::new()
            }
            Some("system") if frame.get("subtype").and_then(Value::as_str) == Some("init") => {
                let mut events = session(frame);
                if !nested {
                    // Only a bounded effective model scalar is retained. Missing or
                    // noncanonical metadata is explicit, so an older init cannot win.
                    let model = frame
                        .get("model")
                        .and_then(Value::as_str)
                        .and_then(|model| super::approval::pinned_model(model, None));
                    events.push(
                        AgUiEvent::Custom {
                            name: "engine.model".into(),
                            value: json!({ "engine": "claude", "model": model }),
                        }
                        .into(),
                    );
                }
                events.extend(init_commands(frame));
                events.extend(init_tools(frame));
                events
            }
            Some("stream_event") if !nested => frame
                .get("event")
                .map_or_else(Vec::new, |event| self.on_stream_event(event)),
            Some("assistant") if !nested => self.on_assistant(frame),
            Some("user") if !nested => {
                let mut events = self.writes_finished(frame);
                events.extend(self.tasks_finished(frame));
                events.extend(on_user(frame));
                events.extend(self.workflows.launched(frame));
                events
            }
            Some("assistant") => vec![nested_subagent_activity(frame)],
            Some("rate_limit_event") => rejected_limit(frame).into_iter().collect(),
            Some("system")
                if !nested && frame.get("subtype").and_then(Value::as_str) == Some("status") =>
            {
                on_system_status(frame)
            }
            Some("system")
                if !nested
                    && frame.get("subtype").and_then(Value::as_str) == Some("compact_boundary") =>
            {
                self.on_compact_boundary(frame)
            }
            Some("result") if self.awaiting.is_some() && self.leftover => {
                // The turn the CLI ran for its own leftovers, ahead of the prompt. If the prompt's own
                // turn never follows (a CLI that does not echo as expected), the run ends on this
                // result after the hold grace instead of waiting forever.
                self.leftover = false;
                self.held = Some(result_outcome(frame));
                self.resumed = false;
                self.compacted_this_turn = false;
                self.post_compact_tokens = None;
                self.post_compact_step_tokens = None;
                session(frame)
            }
            Some("result") => {
                let outcome = result_outcome(frame);
                // The CLI keeps background work running past the turn that launched it, and
                // closing its input would end that work with it.
                if outcome == EngineOutcome::Completed && self.holding() {
                    self.held = Some(outcome);
                    self.resumed = false;
                } else {
                    self.held = None;
                    self.outcome = Some(outcome);
                }
                let mut events = session(frame);
                let context_window = model_context_window(frame);
                if let Some(usage) = frame.get("usage") {
                    events.push(usage_event(usage, context_window));
                }
                if self.compacted_this_turn
                    && let Some(after) = self.post_compact_step_tokens.or(self.post_compact_tokens)
                {
                    events.push(EngineEvent::Usage(ThreadUsage {
                        total_tokens: Some(after),
                        context_window,
                        raw: json!({ "compacted": true, "afterTokens": after }),
                    }));
                }
                self.compacted_this_turn = false;
                self.post_compact_tokens = None;
                self.post_compact_step_tokens = None;
                events
            }
            _ => Vec::new(),
        };
        if before_prompt
            && self.notified
            && !nested
            && matches!(kind, Some("assistant" | "stream_event"))
        {
            // The turn a notification started: shown, but not the prompt's reply (rule 3).
            return events
                .into_iter()
                .map(|event| EngineEvent::Leftover(Box::new(event)))
                .collect();
        }
        events
    }

    fn on_stream_event(&mut self, event: &Value) -> Vec<EngineEvent> {
        self.saw_partials = true;
        let index = event.get("index").and_then(Value::as_u64).unwrap_or(0);
        match event.get("type").and_then(Value::as_str) {
            Some("content_block_start") => {
                let Some(block) = event.get("content_block") else {
                    return Vec::new();
                };
                self.open_block(index, block)
            }
            Some("content_block_delta") => {
                let Some(open) = self.block(index) else {
                    return Vec::new();
                };
                let delta = event.get("delta").cloned().unwrap_or(Value::Null);
                match (&open, delta.get("type").and_then(Value::as_str)) {
                    (Block::Text(id), Some("text_delta")) => text_of(&delta, "text")
                        .map(|text| AgUiEvent::TextMessageContent {
                            message_id: id.clone(),
                            delta: text,
                        })
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                    (Block::Reasoning(id), Some("thinking_delta")) => text_of(&delta, "thinking")
                        .map(|text| AgUiEvent::ReasoningMessageContent {
                            message_id: id.clone(),
                            delta: text,
                        })
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                    (Block::Tool(id), Some("input_json_delta")) => text_of(&delta, "partial_json")
                        .map(|text| AgUiEvent::ToolCallArgs {
                            tool_call_id: id.clone(),
                            delta: text,
                        })
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                    _ => Vec::new(),
                }
            }
            Some("content_block_stop") => {
                let position = self.blocks.iter().position(|(open, _)| *open == index);
                position
                    .map(|position| vec![end_event(&self.blocks.remove(position).1).into()])
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    fn block(&self, index: u64) -> Option<Block> {
        self.blocks
            .iter()
            .find(|(open, _)| *open == index)
            .map(|(_, block)| block.clone())
    }

    fn open_block(&mut self, index: u64, block: &Value) -> Vec<EngineEvent> {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                let id = new_id();
                self.blocks.push((index, Block::Text(id.clone())));
                vec![
                    AgUiEvent::TextMessageStart {
                        message_id: id,
                        role: "assistant".into(),
                    }
                    .into(),
                ]
            }
            Some("thinking") => {
                let id = new_id();
                self.blocks.push((index, Block::Reasoning(id.clone())));
                vec![
                    AgUiEvent::ReasoningMessageStart {
                        message_id: id,
                        role: "reasoning".into(),
                    }
                    .into(),
                ]
            }
            Some("tool_use") => {
                let id = text_of(block, "id").unwrap_or_else(new_id);
                self.blocks.push((index, Block::Tool(id.clone())));
                vec![
                    AgUiEvent::ToolCallStart {
                        tool_call_id: id,
                        tool_call_name: text_of(block, "name").unwrap_or_else(|| "tool".into()),
                    }
                    .into(),
                ]
            }
            _ => Vec::new(),
        }
    }

    fn on_compact_boundary(&mut self, frame: &Value) -> Vec<EngineEvent> {
        let meta = frame.get("compact_metadata");
        let trigger = match meta.and_then(|m| m.get("trigger")).and_then(Value::as_str) {
            Some("manual") => "manual",
            _ => "auto",
        };
        let pre_tokens = meta
            .and_then(|m| m.get("pre_tokens"))
            .and_then(Value::as_u64);
        let post_tokens = meta
            .and_then(|m| m.get("post_tokens"))
            .and_then(Value::as_u64);
        self.compacted_this_turn = true;
        self.post_compact_tokens = post_tokens;
        self.post_compact_step_tokens = None;
        vec![
            AgUiEvent::Custom {
                name: "context.compacted".into(),
                value: json!({
                    "trigger": trigger,
                    "beforeTokens": pre_tokens,
                    "afterTokens": post_tokens,
                }),
            }
            .into(),
        ]
    }

    fn on_assistant(&mut self, frame: &Value) -> Vec<EngineEvent> {
        if self.compacted_this_turn
            && let Some(usage) = frame.pointer("/message/usage")
        {
            let step = token_sum(usage);
            if step > 0 {
                self.post_compact_step_tokens = Some(step);
            }
        }
        let content = frame
            .pointer("/message/content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut events: Vec<EngineEvent> = content
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool_use"))
            .filter_map(|block| {
                Some(EngineEvent::Item(ItemRecord {
                    id: text_of(block, "id")?,
                    kind: "tool_use".to_owned(),
                    raw: block.clone(),
                    exit_code: None,
                }))
            })
            .collect();
        for block in &content {
            events.extend(self.plan_events(block));
            self.write_started(block);
            self.task_started(block);
        }
        if self.saw_partials {
            return events;
        }
        for block in content {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    let text = text_of(&block, "text").unwrap_or_default();
                    if is_compaction_stdout_noise(&text) {
                        continue;
                    }
                    let id = new_id();
                    events.push(
                        AgUiEvent::TextMessageStart {
                            message_id: id.clone(),
                            role: "assistant".into(),
                        }
                        .into(),
                    );
                    events.push(
                        AgUiEvent::TextMessageContent {
                            message_id: id.clone(),
                            delta: text,
                        }
                        .into(),
                    );
                    events.push(AgUiEvent::TextMessageEnd { message_id: id }.into());
                }
                Some("tool_use") => {
                    let id = text_of(&block, "id").unwrap_or_else(new_id);
                    events.push(
                        AgUiEvent::ToolCallStart {
                            tool_call_id: id.clone(),
                            tool_call_name: text_of(&block, "name")
                                .unwrap_or_else(|| "tool".into()),
                        }
                        .into(),
                    );
                    events.push(
                        AgUiEvent::ToolCallArgs {
                            tool_call_id: id.clone(),
                            delta: block.get("input").map(Value::to_string).unwrap_or_default(),
                        }
                        .into(),
                    );
                    events.push(AgUiEvent::ToolCallEnd { tool_call_id: id }.into());
                }
                _ => {}
            }
        }
        events
    }

    /// Remembers what a write tool names until its result says it ran.
    fn write_started(&mut self, block: &Value) {
        if block.get("type").and_then(Value::as_str) != Some("tool_use") {
            return;
        }
        let paths = crate::conversation::checkpoints::claude_write_paths(block);
        if let (false, Some(id)) = (paths.is_empty(), text_of(block, "id")) {
            self.writing.insert(id, paths);
        }
    }

    fn writes_finished(&mut self, frame: &Value) -> Vec<EngineEvent> {
        let empty = Vec::new();
        frame
            .pointer("/message/content")
            .and_then(Value::as_array)
            .unwrap_or(&empty)
            .iter()
            .filter_map(|block| self.writing.remove(block.get("tool_use_id")?.as_str()?))
            .map(EngineEvent::Files)
            .collect()
    }

    /// `TodoWrite` is the plan as a checklist and `ExitPlanMode` carries a proposed
    /// plan. Their input is only whole in the `assistant` frame, which is why this reads
    /// them there and not from the partials.
    fn plan_events(&mut self, block: &Value) -> Vec<EngineEvent> {
        if block.get("type").and_then(Value::as_str) != Some("tool_use") {
            return Vec::new();
        }
        let Some(id) = text_of(block, "id") else {
            return Vec::new();
        };
        let name = block.get("name").and_then(Value::as_str);
        let input = block.get("input").cloned().unwrap_or(Value::Null);
        let events = match name {
            Some("TodoWrite") => vec![
                AgUiEvent::ActivitySnapshot {
                    message_id: "plan".into(),
                    activity_type: "plan".into(),
                    content: todo_content(&input),
                    replace: Some(true),
                }
                .into(),
            ],
            Some("ExitPlanMode") => text_of(&input, "plan")
                .map(|plan| proposed_plan_events(&id, &plan))
                .unwrap_or_default(),
            _ => return Vec::new(),
        };
        if self.plans_seen.insert(id) {
            events
        } else {
            Vec::new()
        }
    }

    /// Claude's modern task tools only report their state in the result, so the
    /// call is held until it arrives.
    fn task_started(&mut self, block: &Value) {
        if block.get("type").and_then(Value::as_str) != Some("tool_use") {
            return;
        }
        let Some(name) = block.get("name").and_then(Value::as_str) else {
            return;
        };
        if !matches!(name, "TaskCreate" | "TaskUpdate" | "TaskList") {
            return;
        }
        if let Some(id) = text_of(block, "id") {
            self.task_calls.insert(
                id,
                (
                    name.to_owned(),
                    block.get("input").cloned().unwrap_or(Value::Null),
                ),
            );
        }
    }

    fn tasks_finished(&mut self, frame: &Value) -> Vec<EngineEvent> {
        let Some(content) = frame.pointer("/message/content").and_then(Value::as_array) else {
            return Vec::new();
        };
        let mut changed = false;
        for block in content {
            if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            let Some(id) = text_of(block, "tool_use_id") else {
                continue;
            };
            let Some((name, input)) = self.task_calls.remove(&id) else {
                continue;
            };
            if block.get("is_error").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let result = task_result(frame, block);
            changed |= self.apply_task(&name, &input, &result);
        }
        if !changed {
            return Vec::new();
        }
        vec![
            AgUiEvent::ActivitySnapshot {
                message_id: "plan".into(),
                activity_type: "plan".into(),
                content: task_content(&self.tasks),
                replace: Some(true),
            }
            .into(),
        ]
    }

    fn apply_task(&mut self, name: &str, input: &Value, result: &Value) -> bool {
        match name {
            "TaskList" => {
                let Some(listed) = result.get("tasks").and_then(Value::as_array) else {
                    return false;
                };
                let mut next = Vec::new();
                for task in listed {
                    let Some(id) = text_of(task, "id") else {
                        continue;
                    };
                    next.push(TaskStep {
                        id,
                        title: text_of(task, "subject").unwrap_or_default(),
                        status: task_status(text_of(task, "status").as_deref())
                            .unwrap_or("pending")
                            .to_owned(),
                    });
                }
                self.tasks = next;
                true
            }
            "TaskCreate" => {
                let created = result.get("task");
                let from_text = created_from_text(result);
                let id = created
                    .and_then(|task| text_of(task, "id"))
                    .or_else(|| from_text.as_ref().map(|(id, _)| id.clone()));
                let title = created
                    .and_then(|task| text_of(task, "subject"))
                    .or_else(|| from_text.map(|(_, subject)| subject))
                    .or_else(|| text_of(input, "subject"));
                let (Some(id), Some(title)) = (id, title) else {
                    return false;
                };
                match self.tasks.iter_mut().find(|task| task.id == id) {
                    Some(task) => task.title = title,
                    None => self.tasks.push(TaskStep {
                        id,
                        title,
                        status: "pending".into(),
                    }),
                }
                true
            }
            "TaskUpdate" => {
                if result.get("success").and_then(Value::as_bool) == Some(false) {
                    return false;
                }
                if let Some(text) = result.as_str()
                    && !text.starts_with("Updated task #")
                {
                    return false;
                }
                let id = text_of(input, "taskId").or_else(|| text_of(result, "taskId"));
                let Some(index) =
                    id.and_then(|id| self.tasks.iter().position(|task| task.id == id))
                else {
                    return false;
                };
                let native = text_of(input, "status");
                if native.as_deref() == Some("deleted") {
                    self.tasks.remove(index);
                    return true;
                }
                let title =
                    text_of(input, "subject").unwrap_or_else(|| self.tasks[index].title.clone());
                let status = native
                    .as_deref()
                    .and_then(|value| task_status(Some(value)))
                    .map(str::to_owned)
                    .unwrap_or_else(|| self.tasks[index].status.clone());
                let changed =
                    self.tasks[index].title != title || self.tasks[index].status != status;
                self.tasks[index].title = title;
                self.tasks[index].status = status;
                changed
            }
            _ => false,
        }
    }

    pub(super) fn close_open_blocks(&mut self) -> Vec<EngineEvent> {
        self.blocks
            .drain(..)
            .map(|(_, block)| end_event(&block).into())
            .collect()
    }
}

fn end_event(block: &Block) -> AgUiEvent {
    match block {
        Block::Text(id) => AgUiEvent::TextMessageEnd {
            message_id: id.clone(),
        },
        Block::Reasoning(id) => AgUiEvent::ReasoningMessageEnd {
            message_id: id.clone(),
        },
        Block::Tool(id) => AgUiEvent::ToolCallEnd {
            tool_call_id: id.clone(),
        },
    }
}

const MAX_NESTED_SUBAGENT_TOOLS: usize = 16;
const MAX_NESTED_SUBAGENT_TEXT_CHARS: usize = 512;

fn nested_subagent_activity(frame: &Value) -> EngineEvent {
    let mut payload = serde_json::Map::new();
    let parent = frame
        .get("parent_tool_use_id")
        .cloned()
        .unwrap_or(Value::Null);
    if let Some(id) = parent.as_str().filter(|id| !id.is_empty()) {
        payload.insert("id".into(), json!(id));
    }
    payload.insert("parentToolCallId".into(), parent);
    payload.insert("status".into(), json!("running"));
    if let Some(model) = frame
        .pointer("/message/model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|model| !model.is_empty())
    {
        payload.insert("model".into(), json!(model));
    }
    if let Some(content) = frame.pointer("/message/content").and_then(Value::as_array) {
        let mut tool_count = 0u64;
        let mut tools = Vec::new();
        let mut snippet: Option<String> = None;
        for block in content {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    tool_count += 1;
                    if tools.len() < MAX_NESTED_SUBAGENT_TOOLS
                        && let Some(name) = block
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                    {
                        tools.push(name.to_owned());
                    }
                }
                Some("text") if snippet.is_none() => {
                    if let Some(text) = block
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                    {
                        let capped: String =
                            text.chars().take(MAX_NESTED_SUBAGENT_TEXT_CHARS).collect();
                        snippet = Some(capped);
                    }
                }
                _ => {}
            }
        }
        if tool_count > 0 {
            payload.insert("toolCount".into(), json!(tool_count));
        }
        if let Some(last) = tools.last() {
            payload.insert("tool".into(), json!(last));
            payload.insert("tools".into(), json!(tools));
        }
        if let Some(text) = snippet {
            payload.insert("text".into(), json!(text));
        }
    }
    AgUiEvent::Custom {
        name: "subagent.activity".into(),
        value: Value::Object(payload),
    }
    .into()
}

fn is_compaction_stdout_noise(text: &str) -> bool {
    text.trim_start()
        .starts_with("<local-command-stdout>Compacted")
}

fn is_compaction_cancelled_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("interrupt") || lower.contains("cancel") || lower.contains("abort")
}

fn is_compaction_failure_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("fail")
        || lower.contains("error")
        || lower.contains("interrupt")
        || lower.contains("cancel")
        || lower.contains("abort")
}

fn on_system_status(frame: &Value) -> Vec<EngineEvent> {
    if frame.get("status").and_then(Value::as_str) == Some("compacting") {
        return vec![
            AgUiEvent::Custom {
                name: "context.compacting".into(),
                value: json!({ "trigger": "auto" }),
            }
            .into(),
        ];
    }
    if frame.get("status").is_none_or(Value::is_null)
        && let Some(event) = compact_failed_event(frame)
    {
        return vec![event];
    }
    Vec::new()
}

fn compact_failed_event(frame: &Value) -> Option<EngineEvent> {
    let result = frame.get("compact_result")?;
    let (message, cancelled) = match result {
        Value::String(text) => {
            if !is_compaction_failure_text(text) {
                return None;
            }
            let trimmed = text.trim();
            (
                (!trimmed.is_empty()).then(|| trimmed.to_owned()),
                is_compaction_cancelled_text(text),
            )
        }
        Value::Object(obj) => {
            let status = obj.get("status").and_then(Value::as_str);
            let outcome = obj.get("outcome").and_then(Value::as_str);
            let msg = obj
                .get("message")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let error_val = obj.get("error");
            let error_msg = error_val
                .and_then(|v| {
                    v.as_str()
                        .or_else(|| v.get("message").and_then(Value::as_str))
                })
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let has_error = match error_val {
                Some(Value::Bool(flag)) => *flag,
                Some(Value::String(text)) => !text.trim().is_empty(),
                Some(Value::Object(_)) => true,
                _ => false,
            };
            let explicit_false = obj.get("success").and_then(Value::as_bool) == Some(false)
                || obj.get("ok").and_then(Value::as_bool) == Some(false);
            let cancelled_flag = obj.get("cancelled").and_then(Value::as_bool) == Some(true)
                || obj.get("canceled").and_then(Value::as_bool) == Some(true)
                || obj.get("interrupted").and_then(Value::as_bool) == Some(true);
            let status_or_outcome_failed = status.is_some_and(is_compaction_failure_text)
                || outcome.is_some_and(is_compaction_failure_text);
            let msg_failed = status.is_none()
                && outcome.is_none()
                && msg.is_some_and(is_compaction_failure_text);
            let failed = has_error
                || explicit_false
                || cancelled_flag
                || status_or_outcome_failed
                || msg_failed;
            if !failed {
                return None;
            }
            let cancelled = cancelled_flag
                || status.is_some_and(is_compaction_cancelled_text)
                || outcome.is_some_and(is_compaction_cancelled_text)
                || error_msg.is_some_and(is_compaction_cancelled_text)
                || msg.is_some_and(is_compaction_cancelled_text);
            let message = msg.or(error_msg).or(status).or(outcome).map(str::to_owned);
            (message, cancelled)
        }
        _ => return None,
    };
    Some(
        AgUiEvent::Custom {
            name: "context.compaction_failed".into(),
            value: json!({
                "trigger": "auto",
                "message": message,
                "cancelled": cancelled,
            }),
        }
        .into(),
    )
}

fn model_context_window(frame: &Value) -> Option<u64> {
    frame
        .get("modelUsage")?
        .as_object()?
        .values()
        .filter_map(|entry| entry.get("contextWindow").and_then(Value::as_u64))
        .filter(|&window| window > 0)
        .max()
}

fn token_sum(usage: &Value) -> u64 {
    let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    count("input_tokens")
        + count("output_tokens")
        + count("cache_read_input_tokens")
        + count("cache_creation_input_tokens")
}

fn usage_event(usage: &Value, context_window: Option<u64>) -> EngineEvent {
    EngineEvent::Usage(ThreadUsage {
        total_tokens: Some(token_sum(usage)),
        context_window,
        raw: usage.clone(),
    })
}

pub(super) fn session(frame: &Value) -> Vec<EngineEvent> {
    text_of(frame, "session_id")
        .map(EngineEvent::Session)
        .into_iter()
        .collect()
}

/// The init frame lists names alone.
fn init_commands(frame: &Value) -> Option<EngineEvent> {
    let names = frame.get("slash_commands")?.as_array()?;
    Some(EngineEvent::Commands(
        names
            .iter()
            .filter_map(Value::as_str)
            .map(|name| (name.to_owned(), String::new()))
            .collect(),
    ))
}

pub(super) fn text_of(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

pub(super) fn on_user(frame: &Value) -> Vec<EngineEvent> {
    let Some(content) = frame.pointer("/message/content").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    for block in content
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool_result"))
    {
        let Some(id) = text_of(block, "tool_use_id") else {
            continue;
        };
        events.push(
            AgUiEvent::ToolCallResult {
                message_id: new_id(),
                tool_call_id: id.clone(),
                content: tool_text(block.get("content")),
                role: Some("tool".into()),
            }
            .into(),
        );
        let outcome = match block.get("is_error") {
            None | Some(Value::Bool(false)) => Some("success"),
            Some(Value::Bool(true)) => Some("failure"),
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
    }
    events
}

fn tool_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

/// Claude reports limits as it goes; only a rejected one stops the turn.
pub(super) fn rejected_limit(frame: &Value) -> Option<EngineEvent> {
    let info = frame.get("rate_limit_info")?;
    (info.get("status").and_then(Value::as_str) == Some("rejected")).then(|| EngineEvent::Limited {
        resets_at: info.get("resetsAt").and_then(Value::as_i64),
    })
}

fn result_outcome(frame: &Value) -> EngineOutcome {
    let failed = frame.get("is_error").and_then(Value::as_bool) == Some(true)
        || frame
            .get("subtype")
            .and_then(Value::as_str)
            .is_some_and(|subtype| subtype != "success");
    if !failed {
        return EngineOutcome::Completed;
    }
    let lost = |text: &str| text.contains(NO_SESSION);
    let errors = frame.get("errors").and_then(Value::as_array).map(|errors| {
        errors
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("; ")
    });
    let message = errors
        .filter(|text| !text.is_empty())
        .or_else(|| text_of(frame, "result").filter(|text| !text.is_empty()))
        .or_else(|| text_of(frame, "subtype"))
        .unwrap_or_else(|| "Claude ended the turn with an error.".to_owned());
    if lost(&message) {
        return EngineOutcome::SessionLost;
    }
    EngineOutcome::Failed(message)
}
