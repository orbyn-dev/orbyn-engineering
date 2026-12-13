//! Helper attribution, state normalization, and path/secret scrubbing for Crew Map and Channel Bots.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use orbyn_contracts as wire;
use orbyn_contracts::{AgUiEvent, FlowSubagentScope, FlowSubagentSource};
use serde_json::Value;

use crate::crew::guard::redact;
use crate::redaction::{Redactor, cut_safely};
use crate::store::{CumulativeTokens, SubagentThreadRow};

/// Maximum helper rows emitted per worker/bot across Flow Map and Channel Bots.
pub(crate) const HELPERS_MAX: usize = 64;

const UNIX_PRIVATE_PREFIXES: &[&str] = &[
    "/Users/",
    "/home/",
    "/tmp/",
    "/var/",
    "/private/",
    "/etc/",
    "/opt/",
    "/Volumes/",
    "/Library/",
    "~/",
];
const FORBIDDEN_AGENT_EXTS: &[&str] = &[".jsonl", ".sqlite", ".sqlite3", ".log"];

fn is_path_terminator(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '"' | '\'' | '`' | ')' | ']' | '}' | '>' | ',' | ';')
}

fn match_private_path_at(text: &str, idx: usize) -> Option<usize> {
    let rest = &text[idx..];
    let prev = text[..idx].chars().next_back();
    let prev_alnum = prev.is_some_and(|c| c.is_ascii_alphanumeric());
    if prev_alnum {
        return None;
    }

    for prefix in UNIX_PRIVATE_PREFIXES {
        if rest.starts_with(prefix) {
            // Avoid matching URL segments like `https://example.com/tmp/x` while catching `file:///Users/x`.
            if prev == Some('/')
                && text[..idx].ends_with("://")
                && !text[..idx].ends_with("file://")
            {
                continue;
            }
            return Some(rest.find(is_path_terminator).unwrap_or(rest.len()));
        }
    }

    let bytes = rest.as_bytes();
    let is_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    let is_unc = rest.starts_with("\\\\")
        && rest.len() > 2
        && !rest[2..].starts_with(is_path_terminator)
        && prev != Some('\\');
    if is_drive || is_unc {
        return Some(rest.find(is_path_terminator).unwrap_or(rest.len()));
    }
    None
}

/// Replaces private host paths (Unix and Windows) with `[path]`, preserving surrounding separators.
pub(crate) fn strip_private_paths(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if let Some(len) = match_private_path_at(text, i) {
            out.push_str("[path]");
            i += len;
        } else {
            let ch = text[i..].chars().next().expect("valid char boundary");
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Sanitizes an engine-reported logical `agentPath` (e.g. `"/root/relay/writer"` -> `"relay/writer"`),
/// rejecting private host paths, log/database file paths, and empty or `"root"` values.
pub(crate) fn sanitize_agent_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || strip_private_paths(trimmed) != trimmed {
        return None;
    }
    if trimmed.split(['/', '\\']).any(|seg| {
        let lower = seg.to_ascii_lowercase();
        FORBIDDEN_AGENT_EXTS.iter().any(|ext| lower.ends_with(ext))
    }) {
        return None;
    }
    let stripped = trimmed
        .strip_prefix("/root/")
        .or_else(|| trimmed.strip_prefix("root/"))
        .unwrap_or(trimmed);
    let b = stripped.as_bytes();
    let has_drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    if stripped.starts_with('/') || stripped.starts_with("\\\\") || has_drive {
        return None;
    }
    let cleaned = stripped.trim_matches('/');
    (!cleaned.is_empty() && cleaned != "root").then(|| cleaned.to_owned())
}

pub(crate) fn scrub_display_text(person: Option<&Redactor>, raw: &str, max: usize) -> String {
    let no_paths = strip_private_paths(raw);
    let safe = redact(&no_paths);
    let trimmed = safe.trim();
    let hidden = person.map_or_else(|| trimmed.to_owned(), |r| r.labelled(trimmed));
    cut_safely(&hidden, max)
}

pub(super) fn flow_node_tokens(c: CumulativeTokens) -> Option<wire::FlowNodeTokens> {
    if c.tokens_in.is_none()
        && c.tokens_out.is_none()
        && c.tokens_cached.is_none()
        && c.tokens_total.is_none()
    {
        return None;
    }
    let input = c.tokens_in.unwrap_or(0);
    let output = c.tokens_out.unwrap_or(0);
    let total = c.tokens_total.or_else(|| {
        (c.tokens_in.is_some() || c.tokens_out.is_some()).then(|| input.saturating_add(output))
    });
    Some(wire::FlowNodeTokens {
        input,
        output,
        cached: c.tokens_cached,
        total,
        unit: "tokens".to_owned(),
    })
}

fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn non_empty_title(scrub: &dyn Fn(&str) -> String, raw: &str, fallback: &str) -> String {
    let scrubbed = scrub(raw);
    if scrubbed.trim().is_empty() {
        fallback.to_owned()
    } else {
        scrubbed
    }
}

fn attempt_or_session_scope(
    caller_run_id: Option<&str>,
    latest_run_id: Option<&str>,
) -> Option<FlowSubagentScope> {
    match caller_run_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(cr) => (latest_run_id == Some(cr)).then_some(FlowSubagentScope::Attempt),
        None => Some(FlowSubagentScope::Session),
    }
}

fn is_terminal_state(state: &str) -> bool {
    matches!(state, "completed" | "failed" | "interrupted")
}

fn normalize_activity_state(status: Option<&str>) -> Option<&'static str> {
    match status? {
        "started" | "inProgress" | "in_progress" | "running" | "pendingInit" | "pending_init" => {
            Some("running")
        }
        "completed" | "done" | "succeeded" | "success" => Some("completed"),
        "failed" | "errored" | "error" => Some("failed"),
        "interrupted" | "cancelled" | "canceled" | "shutdown" | "stopped" => Some("interrupted"),
        _ => None,
    }
}

fn normalize_linked_state(state: &str) -> String {
    match state.trim().to_ascii_lowercase().as_str() {
        "admitted" | "starting" | "running" => "running".to_owned(),
        "awaiting_approval" => "waiting_approval".to_owned(),
        other => other.to_owned(),
    }
}

fn normalize_crew_status(status: &str) -> String {
    match status.trim().to_ascii_lowercase().as_str() {
        "done" | "completed" => "completed".to_owned(),
        "failed" => "failed".to_owned(),
        "stopped" | "cancelled" | "canceled" | "interrupted" => "interrupted".to_owned(),
        "working" | "running" => "running".to_owned(),
        "waiting on approval" | "waiting_approval" => "waiting_approval".to_owned(),
        other if !other.is_empty() => other.to_owned(),
        _ => "running".to_owned(),
    }
}

#[derive(Clone, Debug)]
struct NativeSubagentEntry {
    title: String,
    title_rank: u8,
    state: String,
    agent_thread_id: Option<String>,
}

/// Deduplicating, terminal-monotonic tracker for native `subagent.activity` and tool settlement events.
#[derive(Clone, Debug, Default)]
pub(crate) struct NativeSubagentTracker {
    entries: Vec<NativeSubagentEntry>,
    key_to_idx: HashMap<String, usize>,
    alias_to_idx: HashMap<String, usize>,
}

impl NativeSubagentTracker {
    pub(crate) fn observe_json(&mut self, raw: &str) -> bool {
        serde_json::from_str::<AgUiEvent>(raw)
            .ok()
            .is_some_and(|ev| self.observe_event(&ev))
    }

    pub(crate) fn observe_event(&mut self, event: &AgUiEvent) -> bool {
        match event {
            AgUiEvent::Custom { name, value } if name == "subagent.activity" => {
                self.observe_activity(value)
            }
            AgUiEvent::ToolCallResult { tool_call_id, .. } => {
                self.settle_by_alias(tool_call_id.trim(), "completed")
            }
            AgUiEvent::Custom { name, value } if name == "tool.outcome" => {
                let Some(id) = non_empty_str(value.get("toolCallId")) else {
                    return false;
                };
                match non_empty_str(value.get("outcome")) {
                    Some("failure") => self.settle_by_alias(id, "failed"),
                    Some("success") => self.settle_by_alias(id, "completed"),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn lookup_alias(
        &self,
        prefix: &str,
        id: Option<&str>,
        agent_id: Option<&str>,
    ) -> Option<usize> {
        let id = id?;
        self.alias_to_idx
            .get(id)
            .copied()
            .or_else(|| self.key_to_idx.get(&format!("{prefix}:{id}")).copied())
            .filter(
                |&idx| match (self.entries[idx].agent_thread_id.as_deref(), agent_id) {
                    (Some(existing), Some(next)) => existing == next,
                    _ => true,
                },
            )
    }

    fn observe_activity(&mut self, value: &Value) -> bool {
        let agent_id = non_empty_str(value.get("agentThreadId"));
        let parent_call = non_empty_str(value.get("parentToolCallId"));
        let item_id = non_empty_str(value.get("id"));
        if agent_id.is_none() && parent_call.is_none() && item_id.is_none() {
            return false;
        }
        // Strictly never read `text`, `prompt`, `reasoning`, `transcriptPath`, `args`, or `input`.
        let (title, title_rank) = if let Some(path) =
            non_empty_str(value.get("agentPath")).and_then(sanitize_agent_path)
        {
            (path, 2u8)
        } else if let Some(tool) = non_empty_str(value.get("tool")).filter(|tool| {
            !matches!(
                tool.to_ascii_lowercase().as_str(),
                "text" | "reasoning" | "thinking"
            )
        }) {
            (tool.to_owned(), 1u8)
        } else {
            ("Subagent".to_owned(), 0u8)
        };
        let next_state = normalize_activity_state(
            non_empty_str(value.get("status")).or_else(|| non_empty_str(value.get("kind"))),
        );
        let existing_idx = agent_id
            .and_then(|id| self.key_to_idx.get(&format!("agent:{id}")).copied())
            .or_else(|| self.lookup_alias("call", parent_call, agent_id))
            .or_else(|| self.lookup_alias("item", item_id, agent_id));

        let mut changed = false;
        let idx = if let Some(idx) = existing_idx {
            let entry = &mut self.entries[idx];
            if entry.agent_thread_id.is_none()
                && let Some(atid) = agent_id
            {
                entry.agent_thread_id = Some(atid.to_owned());
                changed = true;
            }
            if (title_rank > entry.title_rank || (title_rank == entry.title_rank && title_rank > 0))
                && entry.title != title
            {
                entry.title = title;
                entry.title_rank = title_rank;
                changed = true;
            }
            if !is_terminal_state(&entry.state)
                && let Some(ns) = next_state
                && entry.state != ns
            {
                entry.state = ns.to_owned();
                changed = true;
            }
            idx
        } else {
            let key = if let Some(id) = agent_id {
                format!("agent:{id}")
            } else if let Some(id) = parent_call {
                format!("call:{id}")
            } else {
                format!("item:{}", item_id.expect("checked non-empty"))
            };
            let idx = self.entries.len();
            self.entries.push(NativeSubagentEntry {
                title,
                title_rank,
                state: next_state.unwrap_or("running").to_owned(),
                agent_thread_id: agent_id.map(str::to_owned),
            });
            self.key_to_idx.insert(key, idx);
            changed = true;
            idx
        };

        if let Some(id) = agent_id {
            self.key_to_idx.entry(format!("agent:{id}")).or_insert(idx);
        }
        for alias in [parent_call, item_id].into_iter().flatten() {
            self.alias_to_idx.entry(alias.to_owned()).or_insert(idx);
        }
        changed
    }

    fn settle_by_alias(&mut self, call_id: &str, terminal_state: &str) -> bool {
        if call_id.is_empty() {
            return false;
        }
        let Some(idx) = self
            .alias_to_idx
            .get(call_id)
            .copied()
            .or_else(|| self.key_to_idx.get(&format!("call:{call_id}")).copied())
            .or_else(|| self.key_to_idx.get(&format!("item:{call_id}")).copied())
        else {
            return false;
        };
        let entry = &mut self.entries[idx];
        if is_terminal_state(&entry.state) || entry.state == terminal_state {
            return false;
        }
        entry.state = terminal_state.to_owned();
        true
    }

    pub(crate) fn agent_thread_ids(&self) -> impl Iterator<Item = &str> + '_ {
        self.entries
            .iter()
            .filter_map(|e| e.agent_thread_id.as_deref())
    }

    pub(crate) fn to_rows(
        &self,
        engine: &str,
        scrub_title: &dyn Fn(&str) -> String,
        scrub_engine: &dyn Fn(&str) -> String,
    ) -> Vec<wire::FlowSubagentRow> {
        let engine_label = scrub_engine(engine);
        self.entries
            .iter()
            .take(HELPERS_MAX)
            .map(|entry| wire::FlowSubagentRow {
                title: non_empty_title(scrub_title, &entry.title, "Subagent"),
                engine: engine_label.clone(),
                state: Some(entry.state.clone()),
                tokens: None,
                source: Some(FlowSubagentSource::Native),
                scope: Some(FlowSubagentScope::Attempt),
            })
            .collect()
    }
}

pub(crate) fn project_linked_subagents(
    sub_rows: &[SubagentThreadRow],
    latest_run_id: Option<&str>,
    tokens: &BTreeMap<String, CumulativeTokens>,
    seen_ids: &mut BTreeSet<String>,
    scrub_title: &dyn Fn(&str) -> String,
    scrub_engine: &dyn Fn(&str) -> String,
    is_crew_child: &dyn Fn(&str) -> bool,
) -> Vec<wire::FlowSubagentRow> {
    let mut rows = Vec::new();
    for sub in sub_rows {
        let Some(scope) = attempt_or_session_scope(sub.parent_run_id.as_deref(), latest_run_id)
        else {
            continue;
        };
        if !seen_ids.insert(sub.thread_id.clone()) {
            continue;
        }
        let source = if is_crew_child(&sub.title) {
            FlowSubagentSource::Crew
        } else {
            FlowSubagentSource::Linked
        };
        rows.push(wire::FlowSubagentRow {
            title: non_empty_title(scrub_title, &sub.title, "Subagent"),
            engine: scrub_engine(&sub.engine),
            state: sub.state.as_deref().map(normalize_linked_state),
            tokens: flow_node_tokens(tokens.get(&sub.thread_id).copied().unwrap_or_default()),
            source: Some(source),
            scope: Some(scope),
        });
        if rows.len() >= HELPERS_MAX {
            break;
        }
    }
    rows
}

pub(crate) struct ActiveCrewHelper<'a> {
    pub task_id: &'a str,
    pub bot_name: &'a str,
    pub engine: &'a str,
    pub state: &'a str,
    pub caller_run_id: Option<&'a str>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn project_crew_outcomes(
    outcome_events: &[String],
    active_helpers: &[ActiveCrewHelper<'_>],
    latest_run_id: Option<&str>,
    seen_ids: &mut BTreeSet<String>,
    scrub_title: &dyn Fn(&str) -> String,
    scrub_engine: &dyn Fn(&str) -> String,
    default_engine: &str,
) -> Vec<wire::FlowSubagentRow> {
    struct CrewRow {
        row: wire::FlowSubagentRow,
        settled: bool,
    }
    let mut order: Vec<String> = Vec::new();
    let mut by_task: HashMap<String, CrewRow> = HashMap::new();

    let mut upsert = |task_id: &str,
                      name: &str,
                      engine: &str,
                      state: &str,
                      scope: FlowSubagentScope,
                      settled: bool| {
        if !settled && by_task.get(task_id).is_some_and(|c| c.settled) {
            return;
        }
        if !by_task.contains_key(task_id) {
            order.push(task_id.to_owned());
        }
        let row = wire::FlowSubagentRow {
            title: non_empty_title(scrub_title, name, "Helper"),
            engine: scrub_engine(engine),
            state: Some(normalize_crew_status(state)),
            tokens: None,
            source: Some(FlowSubagentSource::Crew),
            scope: Some(scope),
        };
        by_task.insert(task_id.to_owned(), CrewRow { row, settled });
    };

    for raw in outcome_events {
        let Ok(parsed) = serde_json::from_str::<Value>(raw) else {
            continue;
        };
        if parsed.get("type").and_then(Value::as_str) != Some("CUSTOM")
            || parsed.get("name").and_then(Value::as_str) != Some("crew.bot_result")
        {
            continue;
        }
        let Some(val) = parsed.get("value") else {
            continue;
        };
        let Some(task_id) = non_empty_str(val.get("taskId")) else {
            continue;
        };
        let Some(scope) =
            attempt_or_session_scope(non_empty_str(val.get("callerRunId")), latest_run_id)
        else {
            continue;
        };
        if let Some(wid) = non_empty_str(val.get("workerThreadId")) {
            seen_ids.insert(wid.to_owned());
        }
        let name = non_empty_str(val.get("botName"))
            .or_else(|| non_empty_str(val.get("botId")))
            .unwrap_or("Helper");
        let engine = non_empty_str(val.get("engine")).unwrap_or(default_engine);
        let status = non_empty_str(val.get("status")).unwrap_or("completed");
        upsert(task_id, name, engine, status, scope, true);
    }

    for active in active_helpers {
        let task_id = active.task_id.trim();
        if task_id.is_empty() {
            continue;
        }
        if let Some(scope) = attempt_or_session_scope(active.caller_run_id, latest_run_id) {
            upsert(
                task_id,
                active.bot_name,
                active.engine,
                active.state,
                scope,
                false,
            );
        }
    }

    order
        .into_iter()
        .take(HELPERS_MAX)
        .filter_map(|id| by_task.remove(&id).map(|c| c.row))
        .collect()
}
