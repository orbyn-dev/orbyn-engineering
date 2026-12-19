use super::super::*;

/// One tool call currently executing inside a run, tracked from `ToolCallStart`
/// until its `ToolCallResult` arrives.
pub(super) struct InFlightTool {
    name: String,
    started_at: tokio::time::Instant,
}

/// Tracks tool calls that have started and not yet returned a `ToolCallResult`.
/// `ToolCallEnd` is intentionally not treated as completion because Claude emits
/// it as soon as tool arguments finish streaming, before execution begins.
#[derive(Default)]
pub(super) struct InFlightTools {
    tools: HashMap<String, InFlightTool>,
}

impl InFlightTools {
    pub(super) fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    pub(super) fn observe(&mut self, event: &AgUiEvent, own_turn: bool, now: tokio::time::Instant) {
        match event {
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } if own_turn => {
                self.tools
                    .entry(tool_call_id.clone())
                    .or_insert_with(|| InFlightTool {
                        name: tool_call_name.clone(),
                        started_at: now,
                    });
            }
            AgUiEvent::ToolCallResult { tool_call_id, .. } => {
                self.tools.remove(tool_call_id);
            }
            _ => {}
        }
    }

    fn oldest(&self) -> Option<(&str, &InFlightTool)> {
        self.tools
            .iter()
            .min_by(|(id_a, tool_a), (id_b, tool_b)| {
                tool_a
                    .started_at
                    .cmp(&tool_b.started_at)
                    .then_with(|| id_a.cmp(id_b))
            })
            .map(|(id, tool)| (id.as_str(), tool))
    }

    pub(super) fn oldest_started_at(&self) -> Option<tokio::time::Instant> {
        self.oldest().map(|(_, tool)| tool.started_at)
    }

    pub(super) fn heartbeat_event(&self, now: tokio::time::Instant) -> AgUiEvent {
        let mut entries: Vec<(&str, &InFlightTool)> = self
            .tools
            .iter()
            .map(|(id, tool)| (id.as_str(), tool))
            .collect();
        entries.sort_by(|(id_a, tool_a), (id_b, tool_b)| {
            tool_a
                .started_at
                .cmp(&tool_b.started_at)
                .then_with(|| id_a.cmp(id_b))
        });
        let elapsed_secs = entries.first().map_or(0, |(_, tool)| {
            now.saturating_duration_since(tool.started_at).as_secs()
        });
        let tools: Vec<&str> = entries.iter().map(|(_, tool)| tool.name.as_str()).collect();
        AgUiEvent::Custom {
            name: "tool.heartbeat".into(),
            value: json!({
                "in_flight": entries.len(),
                "elapsed_secs": elapsed_secs,
                "tools": tools,
            }),
        }
    }

    pub(super) fn stalled_message(&self) -> String {
        match self
            .oldest()
            .map(|(_, tool)| tool.name.trim())
            .filter(|name| !name.is_empty())
        {
            Some(name) => format!(
                "This delegated run stopped responding while running `{name}`, so it was ended."
            ),
            None => "This delegated run stopped responding, so it was ended.".into(),
        }
    }
}

const LAST_STEP_ARGS_MAX_CHARS: usize = 240;
const LAST_STEP_ARGS_BUFFER_CHARS: usize = 1024;
const LAST_OUTPUT_TAIL_MAX_CHARS: usize = 300;

struct TrackedToolCall {
    name: String,
    args: String,
    args_chars: usize,
}

/// Tracks the most recent tool call and bounded output tail for a run so stall
/// termination can report where the run stopped without leaking secrets.
#[derive(Default)]
pub(super) struct LastStepTracker {
    calls: HashMap<String, TrackedToolCall>,
    last_tool_id: Option<String>,
    last_tool_name: Option<String>,
    last_args_summary: Option<String>,
    last_output_tail: Option<String>,
}

impl LastStepTracker {
    pub(super) fn observe(&mut self, event: &AgUiEvent, own_turn: bool) {
        if !own_turn {
            return;
        }
        match event {
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                self.calls.insert(
                    tool_call_id.clone(),
                    TrackedToolCall {
                        name: tool_call_name.clone(),
                        args: String::new(),
                        args_chars: 0,
                    },
                );
                self.last_tool_id = Some(tool_call_id.clone());
                self.last_tool_name = Some(tool_call_name.clone());
                self.last_args_summary = None;
                self.last_output_tail = None;
            }
            AgUiEvent::ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                if let Some(call) = self.calls.get_mut(tool_call_id) {
                    if call.args_chars < LAST_STEP_ARGS_BUFFER_CHARS {
                        let remaining = LAST_STEP_ARGS_BUFFER_CHARS - call.args_chars;
                        for ch in delta.chars().take(remaining) {
                            call.args.push(ch);
                            call.args_chars += 1;
                        }
                    }
                    if self.last_tool_id.as_deref() == Some(tool_call_id.as_str()) {
                        self.last_args_summary = Some(call.args.clone());
                    }
                }
            }
            AgUiEvent::ToolCallResult {
                tool_call_id,
                content,
                ..
            } => {
                if let Some(call) = self.calls.remove(tool_call_id) {
                    self.last_tool_id = Some(tool_call_id.clone());
                    self.last_tool_name = Some(call.name);
                    self.last_args_summary = (!call.args.is_empty()).then_some(call.args);
                }
                self.last_output_tail = capture_output_tail(content);
            }
            _ => {}
        }
    }

    pub(super) fn last_step_summary(&self) -> Option<String> {
        let raw_name = self.last_tool_name.as_deref()?;
        let name = sanitize_single_line(&crate::redaction::Redactor::locked().labelled(raw_name));
        if name.is_empty() {
            return None;
        }
        let args = self
            .last_args_summary
            .as_deref()
            .map(|raw| {
                let redacted = crate::redaction::Redactor::locked().labelled(raw);
                let sanitized = sanitize_single_line(&redacted);
                crate::redaction::cut_safely(&sanitized, LAST_STEP_ARGS_MAX_CHARS)
            })
            .filter(|s| !s.is_empty());
        Some(match args {
            Some(args) => format!("{name} ({args})"),
            None => name,
        })
    }

    pub(super) fn last_output_tail(&self) -> Option<&str> {
        self.last_output_tail
            .as_deref()
            .filter(|tail| !tail.is_empty())
    }
}

fn sanitize_single_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_space = false;
    for ch in text.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

pub(super) fn tail_chars_safely(text: &str, max_chars: usize) -> String {
    let total_chars = text.chars().count();
    if total_chars <= max_chars {
        return text.to_owned();
    }
    let skip = total_chars - max_chars;
    let mut start = text
        .char_indices()
        .nth(skip)
        .map_or(text.len(), |(idx, _)| idx);
    if let Some(open) = text[..start].rfind('[')
        && text[open..].starts_with("[hidden: ")
        && !text[open..start].contains(']')
    {
        start = open;
    }
    text[start..].trim_start().to_owned()
}

fn capture_output_tail(content: &str) -> Option<String> {
    const SCAN_BYTES: usize = 16 * 1024;
    let slice = if content.len() > SCAN_BYTES {
        let mut start = content.len() - SCAN_BYTES;
        while !content.is_char_boundary(start) {
            start += 1;
        }
        &content[start..]
    } else {
        content
    };
    let redacted = crate::redaction::Redactor::locked().labelled(slice);
    let sanitized = sanitize_single_line(&redacted);
    if sanitized.is_empty() {
        return None;
    }
    Some(tail_chars_safely(&sanitized, LAST_OUTPUT_TAIL_MAX_CHARS))
}

const NATIVE_READ_ARGS_MAX_CHARS: usize = 4096;

/// Wraps the native file-read tracker with the route gate and recording call.
pub(super) struct NativeReads {
    enabled: bool,
    tracker: NativeSkillReadTracker,
}

impl NativeReads {
    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            tracker: NativeSkillReadTracker::default(),
        }
    }

    pub(super) fn observe(
        &mut self,
        event: &AgUiEvent,
        own_turn: bool,
        core: &crate::app::Core,
        run_id: &str,
        thread: &orbyn_contracts::Thread,
    ) {
        if !self.enabled {
            return;
        }
        if let Some((tool_name, args)) = self.tracker.observe(event, own_turn)
            && let Err(error) = core.note_native_skill_read_tool(
                run_id,
                &thread.project_id,
                std::path::Path::new(&thread.cwd),
                &tool_name,
                &args,
            )
        {
            tracing::debug!(%error, "could not record native skill read");
        }
    }
}

#[derive(Default)]
struct PendingNativeRead {
    tool_name: String,
    args: String,
    result_seen: bool,
    outcome: Option<bool>,
}

/// Tracks file-read tool calls until both a result and a successful `tool.outcome`
/// arrive, in either host order (Claude result-first, ACP/Codex outcome-first).
#[derive(Default)]
pub(super) struct NativeSkillReadTracker {
    calls: HashMap<String, PendingNativeRead>,
}

impl NativeSkillReadTracker {
    fn successful(&mut self, tool_call_id: &str) -> Option<(String, String)> {
        let ready = self
            .calls
            .get(tool_call_id)
            .is_some_and(|call| call.result_seen && call.outcome == Some(true));
        if !ready {
            return None;
        }
        let call = self.calls.remove(tool_call_id)?;
        Some((call.tool_name, call.args))
    }

    pub(super) fn observe(
        &mut self,
        event: &AgUiEvent,
        own_turn: bool,
    ) -> Option<(String, String)> {
        if !own_turn {
            return None;
        }
        match event {
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                if crate::crew::decisions::telemetry::is_native_file_read_tool(tool_call_name) {
                    self.calls.insert(
                        tool_call_id.clone(),
                        PendingNativeRead {
                            tool_name: tool_call_name.clone(),
                            ..Default::default()
                        },
                    );
                } else {
                    self.calls.remove(tool_call_id);
                }
            }
            AgUiEvent::ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                if let Some(call) = self.calls.get_mut(tool_call_id) {
                    let remaining =
                        NATIVE_READ_ARGS_MAX_CHARS.saturating_sub(call.args.chars().count());
                    if remaining > 0 {
                        call.args.extend(delta.chars().take(remaining));
                    }
                }
            }
            AgUiEvent::ToolCallResult {
                tool_call_id,
                content,
                ..
            } => {
                if content.trim_start().starts_with("<tool_use_error>") {
                    self.calls.remove(tool_call_id);
                    return None;
                }
                if let Some(call) = self.calls.get_mut(tool_call_id) {
                    call.result_seen = true;
                }
                return self.successful(tool_call_id);
            }
            AgUiEvent::Custom { name, value } if name == "tool.outcome" => {
                let tool_call_id = value
                    .get("toolCallId")
                    .and_then(serde_json::Value::as_str)?;
                if !self.calls.contains_key(tool_call_id) {
                    return None;
                }
                if value.get("outcome").and_then(serde_json::Value::as_str) != Some("success") {
                    self.calls.remove(tool_call_id);
                    return None;
                }
                if let Some(call) = self.calls.get_mut(tool_call_id) {
                    call.outcome = Some(true);
                }
                return self.successful(tool_call_id);
            }
            _ => {}
        }
        None
    }
}

/// Tracks genuinely held human approvals and questions for one run, so a channel
/// bot enters `WaitingApproval` only while at least one human decision is pending
/// and exits as soon as the last one resolves.
#[derive(Clone)]
pub(super) struct HumanWaitTracker {
    crew: Option<Arc<crate::app::Core>>,
    thread_id: String,
    pending: Arc<Mutex<usize>>,
}

impl HumanWaitTracker {
    pub(super) fn new(crew: Option<Arc<crate::app::Core>>, thread_id: String) -> Self {
        Self {
            crew,
            thread_id,
            pending: Arc::new(Mutex::new(0)),
        }
    }

    pub(super) fn observe(&self, waiting: bool) {
        let Some(core) = &self.crew else {
            return;
        };
        let mut count = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if waiting {
            let was = *count;
            *count += 1;
            if was == 0 {
                core.crew_channel_observe_approval(&self.thread_id, true);
            }
        } else {
            *count = count.saturating_sub(1);
            if *count == 0 {
                core.crew_channel_observe_approval(&self.thread_id, false);
            }
        }
    }
}
