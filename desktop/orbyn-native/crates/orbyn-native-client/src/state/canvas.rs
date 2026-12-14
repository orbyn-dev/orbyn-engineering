//! Pure-Rust thread canvas view model: transcript messages, streaming deltas, tool calls,
//! inline approval cards, Crew handoff arcs, and session plan sync.

use orbyn_contracts::{
    AgUiEvent, Approval, ApprovalState, DelegatedBotSummary, QuestionRequest, QuestionState,
    SessionPlanState, Thread, ThreadBotsResponse, ThreadChannelState, ThreadMessage,
};
use serde_json::Value;

use crate::sse::{StreamControlKind, StreamEvent, StreamTopic};
use crate::state::links::{FileReference, parse_file_references};

/// Message speaker/block kind in the thread canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasTurnRole {
    User,
    Assistant,
    Reasoning,
    System,
    Tool,
}

/// Live or completed tool invocation rendered in the thread canvas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanvasToolCall {
    pub tool_call_id: String,
    pub name: String,
    pub args: String,
    pub result: Option<String>,
    pub finished: bool,
    pub exit_code: Option<i64>,
    pub failed: bool,
}

/// Message item in the thread canvas with parsed workspace-confined [`FileReference`]s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanvasMessage {
    pub id: String,
    pub seq: Option<i64>,
    pub role: CanvasTurnRole,
    pub text: String,
    pub ts: String,
    pub streaming: bool,
    pub file_refs: Vec<FileReference>,
    pub tool_calls: Vec<CanvasToolCall>,
}

/// Payload variant for [`InlineApprovalCard`].
#[derive(Debug, Clone, PartialEq)]
pub enum InlineApprovalKind {
    Approval(Approval),
    Question(QuestionRequest),
}

/// Inline "Needs you" card anchored in the thread canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineApprovalCard {
    pub id: String,
    pub thread_id: String,
    pub run_id: String,
    pub summary: String,
    pub kind: InlineApprovalKind,
    pub pending: bool,
}

/// Recorded bot-to-bot handoff arc from a `CrewChannel` update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrewHandoffArc {
    pub task_id: String,
    pub sender_bot_id: String,
    pub recipient_bot_id: String,
    pub timestamp: String,
}

#[derive(Default)]
struct ToolPatch<'a> {
    name: Option<&'a str>,
    args_delta: Option<&'a str>,
    result: Option<&'a str>,
    finished: bool,
    exit_code: Option<i64>,
    failed: bool,
}

impl<'a> ToolPatch<'a> {
    fn finished(exit_code: Option<i64>, failed: bool) -> Self {
        Self {
            finished: true,
            exit_code,
            failed,
            ..Self::default()
        }
    }
}

/// Reactive state for the active thread conversation canvas.
#[derive(Debug, Clone, Default)]
pub struct ThreadCanvasState {
    pub thread_id: Option<String>,
    pub workspace_root: Option<String>,
    pub messages: Vec<CanvasMessage>,
    pub tool_calls: Vec<CanvasToolCall>,
    pub pending_approvals: Vec<InlineApprovalCard>,
    pub session_plan: Option<SessionPlanState>,
    pub crew_state: ThreadChannelState,
    pub crew_bots: Vec<DelegatedBotSummary>,
    pub handoff_arcs: Vec<CrewHandoffArc>,
    pub active_run_id: Option<String>,
    pub last_seq: Option<i64>,
    pub needs_rehydrate: bool,
}

impl ThreadCanvasState {
    pub fn new(workspace_root: Option<String>) -> Self {
        Self {
            workspace_root,
            ..Self::default()
        }
    }

    /// Hydrates the canvas from fetched thread metadata, messages, approvals, questions, plan, and bots.
    pub fn load_thread(
        &mut self,
        thread: &Thread,
        messages: Vec<ThreadMessage>,
        approvals: Vec<Approval>,
        questions: Vec<QuestionRequest>,
        session_plan: Option<SessionPlanState>,
        bots: Option<ThreadBotsResponse>,
    ) {
        self.thread_id = Some(thread.id.clone());
        self.workspace_root = if thread.cwd.trim().is_empty() {
            None
        } else {
            Some(thread.cwd.clone())
        };
        let root = self.workspace_root.as_deref();
        self.messages = messages
            .into_iter()
            .map(|m| to_canvas_msg(m, root))
            .collect();
        self.tool_calls.clear();
        self.pending_approvals.clear();
        for a in approvals {
            if a.thread_id == thread.id && a.state == ApprovalState::Pending {
                self.upsert_approval(a);
            }
        }
        for q in questions {
            if q.thread_id == thread.id && q.state == QuestionState::Pending {
                self.upsert_question(q);
            }
        }
        self.session_plan = session_plan;
        if let Some(b) = bots {
            self.crew_state = b.state;
            self.crew_bots = b.bots;
        } else {
            self.crew_state = ThreadChannelState::Idle;
            self.crew_bots.clear();
        }
        self.handoff_arcs.clear();
        self.active_run_id = thread.active_run.as_ref().map(|r| r.id.clone());
        self.last_seq = None;
        self.needs_rehydrate = false;
    }

    /// Marks an inline approval or question card resolved by id.
    pub fn resolve_approval(&mut self, id: &str) {
        self.pending_approvals.retain(|card| card.id != id);
    }

    /// Applies a decoded [`StreamEvent`] to the thread canvas state.
    pub fn apply_stream_event(&mut self, event: &StreamEvent) {
        match event {
            StreamEvent::Thread { event: te, .. } if self.matches_thread(&te.thread_id) => {
                if let Some(seen) = self.last_seq
                    && te.seq <= seen
                {
                    return;
                }
                self.last_seq = Some(te.seq);
                self.apply_agui_event(&te.event, &te.ts, Some(te.seq));
            }
            StreamEvent::ApprovalRequested(a) if self.matches_thread(&a.thread_id) => {
                self.upsert_approval(a.clone());
            }
            StreamEvent::QuestionRequested(q) if self.matches_thread(&q.thread_id) => {
                self.upsert_question(q.clone());
            }
            StreamEvent::SessionPlanUpdated { thread_id, state }
                if thread_id
                    .as_deref()
                    .is_none_or(|id| self.matches_thread(id)) =>
            {
                self.session_plan = Some(state.clone());
            }
            StreamEvent::CrewChannel { event: ce, .. } if self.matches_thread(&ce.thread_id) => {
                self.crew_state = ce.state;
                self.crew_bots = ce.bots.clone();
                if let Some(h) = &ce.handoff {
                    self.handoff_arcs.push(CrewHandoffArc {
                        task_id: h.task_id.clone(),
                        sender_bot_id: h.sender_bot_id.clone(),
                        recipient_bot_id: h.recipient_bot_id.clone(),
                        timestamp: ce.timestamp.clone(),
                    });
                }
            }
            StreamEvent::ToolCall(tc) => {
                let p = ToolPatch {
                    name: tc.tool_call_name.as_deref(),
                    args_delta: tc.args_delta.as_deref(),
                    result: tc.result.as_deref(),
                    finished: tc.finished,
                    exit_code: tc.exit_code,
                    failed: false,
                };
                self.apply_tool(&tc.tool_call_id, p);
            }
            StreamEvent::Control(c) if c.kind == StreamControlKind::Resync => {
                if let StreamTopic::Thread(id) = &c.topic
                    && self.matches_thread(id)
                {
                    self.last_seq = None;
                    self.needs_rehydrate = true;
                }
            }
            _ => {}
        }
    }

    fn matches_thread(&self, thread_id: &str) -> bool {
        self.thread_id.as_deref().is_none_or(|id| id == thread_id)
    }

    fn apply_agui_event(&mut self, event: &AgUiEvent, ts: &str, seq: Option<i64>) {
        match event {
            AgUiEvent::RunStarted { run_id, .. } => self.active_run_id = Some(run_id.clone()),
            AgUiEvent::RunFinished { .. } | AgUiEvent::RunError { .. } => {
                self.active_run_id = None;
                self.messages.iter_mut().for_each(|m| m.streaming = false);
            }
            AgUiEvent::TextMessageStart { message_id, role } => {
                self.ensure_message(message_id, parse_role(role), ts, seq, true);
            }
            AgUiEvent::ReasoningMessageStart { message_id, .. } => {
                self.ensure_message(message_id, CanvasTurnRole::Reasoning, ts, seq, true);
            }
            AgUiEvent::TextMessageContent { message_id, delta } => {
                self.append_delta(message_id, CanvasTurnRole::Assistant, delta, ts, seq);
            }
            AgUiEvent::ReasoningMessageContent { message_id, delta } => {
                self.append_delta(message_id, CanvasTurnRole::Reasoning, delta, ts, seq);
            }
            AgUiEvent::TextMessageEnd { message_id }
            | AgUiEvent::ReasoningMessageEnd { message_id } => self.finish_message(message_id),
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                self.apply_tool(
                    tool_call_id,
                    ToolPatch {
                        name: Some(tool_call_name),
                        ..Default::default()
                    },
                );
            }
            AgUiEvent::ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                self.apply_tool(
                    tool_call_id,
                    ToolPatch {
                        args_delta: Some(delta),
                        ..Default::default()
                    },
                );
            }
            AgUiEvent::ToolCallEnd { tool_call_id } => {
                self.apply_tool(tool_call_id, ToolPatch::finished(None, false));
            }
            AgUiEvent::ToolCallResult {
                tool_call_id,
                content,
                ..
            } => {
                self.apply_tool(
                    tool_call_id,
                    ToolPatch {
                        result: Some(content),
                        finished: true,
                        ..Default::default()
                    },
                );
            }
            AgUiEvent::ActivitySnapshot {
                activity_type,
                content,
                ..
            } => {
                if activity_type == "approval"
                    && let Ok(a) = serde_json::from_value::<Approval>(content.clone())
                {
                    self.upsert_approval(a);
                } else if activity_type == "question"
                    && let Ok(q) = serde_json::from_value::<QuestionRequest>(content.clone())
                {
                    self.upsert_question(q);
                }
            }
            AgUiEvent::Custom { name, value } => self.apply_custom_event(name, value),
            AgUiEvent::Raw { .. } => {}
        }
    }

    fn apply_custom_event(&mut self, name: &str, value: &Value) {
        let tc_id = value.get("toolCallId").and_then(Value::as_str);
        match name {
            "tool.outcome" if value.get("outcome").and_then(Value::as_str) == Some("failure") => {
                if let Some(id) = tc_id {
                    self.apply_tool(id, ToolPatch::finished(None, true));
                }
            }
            "tool.finished" => {
                if let Some(id) = tc_id {
                    let exit = value.get("exitCode").and_then(Value::as_i64);
                    self.apply_tool(id, ToolPatch::finished(exit, false));
                }
            }
            "session_plan" | "session_plan.updated" => {
                if let Ok(plan) = serde_json::from_value::<SessionPlanState>(value.clone()) {
                    self.session_plan = Some(plan);
                }
            }
            _ => {}
        }
    }

    fn ensure_message(
        &mut self,
        id: &str,
        role: CanvasTurnRole,
        ts: &str,
        seq: Option<i64>,
        streaming: bool,
    ) {
        if let Some(msg) = self.messages.iter_mut().find(|m| m.id == id) {
            msg.streaming = streaming;
            return;
        }
        self.messages.push(CanvasMessage {
            id: id.to_owned(),
            seq,
            role,
            text: String::new(),
            ts: ts.to_owned(),
            streaming,
            file_refs: Vec::new(),
            tool_calls: Vec::new(),
        });
    }

    fn append_delta(
        &mut self,
        id: &str,
        role: CanvasTurnRole,
        delta: &str,
        ts: &str,
        seq: Option<i64>,
    ) {
        self.ensure_message(id, role, ts, seq, true);
        let root = self.workspace_root.as_deref();
        if let Some(msg) = self.messages.iter_mut().find(|m| m.id == id) {
            msg.text.push_str(delta);
            msg.file_refs = parse_file_references(&msg.text, root);
        }
    }

    fn finish_message(&mut self, id: &str) {
        let root = self.workspace_root.as_deref();
        if let Some(msg) = self.messages.iter_mut().find(|m| m.id == id) {
            msg.streaming = false;
            msg.file_refs = parse_file_references(&msg.text, root);
        }
    }

    fn apply_tool(&mut self, tool_call_id: &str, patch: ToolPatch<'_>) {
        let idx = if let Some(i) = self
            .tool_calls
            .iter()
            .position(|tc| tc.tool_call_id == tool_call_id)
        {
            i
        } else {
            self.tool_calls.push(CanvasToolCall {
                tool_call_id: tool_call_id.to_owned(),
                name: patch.name.unwrap_or("tool").to_owned(),
                args: String::new(),
                result: None,
                finished: false,
                exit_code: None,
                failed: false,
            });
            self.tool_calls.len() - 1
        };
        let entry = &mut self.tool_calls[idx];
        if let Some(n) = patch.name {
            entry.name = n.to_owned();
        }
        if let Some(delta) = patch.args_delta {
            entry.args.push_str(delta);
        }
        if let Some(res) = patch.result {
            entry.result = Some(res.to_owned());
        }
        entry.finished |= patch.finished;
        if let Some(code) = patch.exit_code {
            entry.exit_code = Some(code);
            entry.failed |= code != 0;
        }
        entry.failed |= patch.failed;

        let updated = entry.clone();
        if let Some(last) = self
            .messages
            .iter_mut()
            .rev()
            .find(|m| m.role == CanvasTurnRole::Assistant)
        {
            if let Some(existing) = last
                .tool_calls
                .iter_mut()
                .find(|tc| tc.tool_call_id == tool_call_id)
            {
                *existing = updated;
            } else {
                last.tool_calls.push(updated);
            }
        }
    }

    fn upsert_approval(&mut self, a: Approval) {
        let (pending, id, tid, rid, sum) = (
            a.state == ApprovalState::Pending,
            a.id.clone(),
            a.thread_id.clone(),
            a.run_id.clone(),
            a.summary.clone(),
        );
        self.upsert_card(pending, &id, tid, rid, sum, InlineApprovalKind::Approval(a));
    }

    fn upsert_question(&mut self, q: QuestionRequest) {
        let (pending, id, tid, rid) = (
            q.state == QuestionState::Pending,
            q.id.clone(),
            q.thread_id.clone(),
            q.run_id.clone(),
        );
        let sum = q
            .questions
            .first()
            .map_or_else(|| "Question".to_owned(), |i| i.question.clone());
        self.upsert_card(pending, &id, tid, rid, sum, InlineApprovalKind::Question(q));
    }

    fn upsert_card(
        &mut self,
        is_pending: bool,
        id: &str,
        thread_id: String,
        run_id: String,
        summary: String,
        kind: InlineApprovalKind,
    ) {
        if !is_pending {
            self.pending_approvals.retain(|c| c.id != id);
            return;
        }
        let card = InlineApprovalCard {
            id: id.to_owned(),
            thread_id,
            run_id,
            summary,
            kind,
            pending: true,
        };
        if let Some(existing) = self.pending_approvals.iter_mut().find(|c| c.id == id) {
            *existing = card;
        } else {
            self.pending_approvals.push(card);
        }
    }
}

fn parse_role(role: &str) -> CanvasTurnRole {
    match role {
        "user" => CanvasTurnRole::User,
        "reasoning" => CanvasTurnRole::Reasoning,
        "system" => CanvasTurnRole::System,
        "tool" => CanvasTurnRole::Tool,
        _ => CanvasTurnRole::Assistant,
    }
}

fn to_canvas_msg(m: ThreadMessage, root: Option<&str>) -> CanvasMessage {
    let file_refs = parse_file_references(&m.text, root);
    CanvasMessage {
        id: m.message_id,
        seq: Some(m.seq),
        role: parse_role(&m.role),
        text: m.text,
        ts: m.ts,
        streaming: false,
        file_refs,
        tool_calls: Vec::new(),
    }
}
