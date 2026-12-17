//! Trusted Explain tool-call grouping: recorded Code Mode runs joined to their parent tool call.
//!
//! No provider parent id is stored on a Code Run record. The read model therefore joins only
//! recorded facts, without proximity or name-only guessing:
//!
//! 1. a recorded `code_run` row of this thread (server-generated run id, valid id, non-empty calls);
//! 2. a recorded `ToolCallStart` in the same thread whose tool name is Orbyn's `orbyn_code_run`
//!    (bare or namespaced `mcp__orbyn_engineering__` / `orbyn_engineering.`);
//! 3. that call's recorded `ToolCallResult` reply must carry the same run id (or, when no reply run
//!    id can be read, a resume call's `run_id` argument must name it).
//!
//! Children are the recorded `code_run_calls` rows of the matched run. A run with no matching parent
//! call, or a parent call with no matching recorded run, produces no group. Records/events that do
//! not parse are skipped. Everything is bounded and scoped to the requested thread.

use std::collections::{HashMap, HashSet};

use orbyn_contracts::{
    AgUiEvent, ThreadEvent, ThreadToolGroups, ToolCallGroup, ToolCallGroupChild,
};
use serde_json::Value;

use crate::app::Core;
use crate::error::Result;
use crate::store::Store;

/// The safe display label for the matched parent tool call.
const PARENT_DESCRIPTION: &str = "Code Mode run";
const CHILD_ID_PREFIX: &str = "code-run:";
const MAX_TOOL_GROUP_RUNS: u32 = 20;
const MAX_TOOL_EVENTS: u32 = 2_000;
const MAX_GROUP_CHILDREN: usize = 200;
const MAX_TOOL_CALL_ID_CHARS: usize = 200;
const MAX_TOOL_NAME_CHARS: usize = 200;
const MAX_ARG_BYTES: usize = 128 * 1024;
const MAX_RESULT_BYTES: usize = 512 * 1024;

impl Core {
    /// Trusted Code Mode parent -> child tool-call groups for one thread. Scope is strict: only
    /// recorded runs and tool events of `thread_id` participate, so a worker's groups never leak
    /// into its parent (or the reverse). Callers pass the worker thread id they are explaining.
    pub fn crew_thread_tool_groups(&self, thread_id: &str) -> Result<ThreadToolGroups> {
        self.crew_preview_only()?;
        let _thread = self.store.thread(thread_id)?;
        tool_groups_for_thread(&self.store, thread_id)
    }
}

#[derive(Default)]
struct Accum {
    tool_call_id: String,
    tool_name: String,
    start_seq: i64,
    args: String,
    args_truncated: bool,
    result: Option<String>,
}

/// Builds the bounded read model from recorded runs and recorded tool events of one thread.
pub(crate) fn tool_groups_for_thread(store: &Store, thread_id: &str) -> Result<ThreadToolGroups> {
    let empty = || ThreadToolGroups {
        thread_id: thread_id.to_owned(),
        groups: Vec::new(),
    };
    let runs = store.code_runs_of(thread_id, MAX_TOOL_GROUP_RUNS)?;
    if runs.is_empty() {
        return Ok(empty());
    }
    let events = store.thread_tool_events(thread_id, MAX_TOOL_EVENTS)?;
    let calls = collect_tool_calls(&events);
    let mut matched: Vec<(i64, ToolCallGroup)> = Vec::new();
    let mut used_parents: HashSet<String> = HashSet::new();
    for run in runs {
        if !valid_run_id(&run.run_id) {
            continue;
        }
        let Some(parent) = parent_for_run(&calls, &run.run_id) else {
            continue;
        };
        if !used_parents.insert(parent.tool_call_id.clone()) {
            continue;
        }
        let Ok(stored_calls) = store.code_calls(&run.run_id) else {
            // A malformed calls row must not hide the rest of the thread's groups.
            continue;
        };
        let children = children_for_run(&run.run_id, &stored_calls);
        if children.is_empty() {
            continue;
        }
        let child_count = u32::try_from(children.len()).unwrap_or(u32::MAX);
        matched.push((
            parent.start_seq,
            ToolCallGroup {
                parent_tool_call_id: parent.tool_call_id.clone(),
                parent_tool_name: parent.tool_name.clone(),
                parent_description: PARENT_DESCRIPTION.to_owned(),
                run_id: run.run_id,
                trusted: true,
                child_count,
                children,
            },
        ));
    }
    matched.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.parent_tool_call_id.cmp(&right.1.parent_tool_call_id))
    });
    Ok(ThreadToolGroups {
        thread_id: thread_id.to_owned(),
        groups: matched.into_iter().map(|(_, group)| group).collect(),
    })
}

fn collect_tool_calls(events: &[ThreadEvent]) -> HashMap<String, Accum> {
    let mut calls: HashMap<String, Accum> = HashMap::new();
    for event in events {
        match &event.event {
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                let id = tool_call_id.trim();
                let name = tool_call_name.trim();
                if id.is_empty() || name.is_empty() || id.chars().count() > MAX_TOOL_CALL_ID_CHARS {
                    continue;
                }
                calls.entry(id.to_owned()).or_insert_with(|| Accum {
                    tool_call_id: id.to_owned(),
                    tool_name: clip_chars(name, MAX_TOOL_NAME_CHARS),
                    start_seq: event.seq,
                    ..Accum::default()
                });
            }
            AgUiEvent::ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                if let Some(call) = calls.get_mut(tool_call_id.trim())
                    && !call.args_truncated
                {
                    if call.args.len().saturating_add(delta.len()) <= MAX_ARG_BYTES {
                        call.args.push_str(delta);
                    } else {
                        call.args_truncated = true;
                        call.args.clear();
                    }
                }
            }
            AgUiEvent::ToolCallResult {
                tool_call_id,
                content,
                ..
            } => {
                if let Some(call) = calls.get_mut(tool_call_id.trim()) {
                    if content.len() <= MAX_RESULT_BYTES {
                        call.result = Some(content.clone());
                    } else {
                        call.result = None;
                    }
                }
            }
            _ => {}
        }
    }
    calls
}

/// The earliest recorded Orbyn `orbyn_code_run` call in this thread whose reply or resume argument
/// names `run_id`. A reply that names a different run is never overridden by its arguments.
fn parent_for_run<'a>(calls: &'a HashMap<String, Accum>, run_id: &str) -> Option<&'a Accum> {
    let mut candidates: Vec<&Accum> = calls
        .values()
        .filter(|call| {
            if !is_code_run_tool(&call.tool_name) {
                return false;
            }
            match call.result.as_deref().and_then(reply_run_id) {
                Some(found) => found == run_id,
                None => !call.args_truncated && args_run_id(&call.args).as_deref() == Some(run_id),
            }
        })
        .collect();
    candidates.sort_by(|left, right| {
        left.start_seq
            .cmp(&right.start_seq)
            .then_with(|| left.tool_call_id.cmp(&right.tool_call_id))
    });
    candidates.into_iter().next()
}

fn children_for_run(
    run_id: &str,
    stored: &[crate::store::code_runs::StoredCodeCall],
) -> Vec<ToolCallGroupChild> {
    let mut seen = HashSet::new();
    let mut children = Vec::new();
    for call in stored {
        if children.len() >= MAX_GROUP_CHILDREN {
            break;
        }
        let tool = call.tool.trim();
        if tool.is_empty()
            || call.idx == 0
            || !seen.insert(call.idx)
            || !matches!(call.status.as_str(), "running" | "ok" | "failed" | "denied")
        {
            continue;
        }
        children.push(ToolCallGroupChild {
            tool_call_id: format!("{CHILD_ID_PREFIX}{run_id}:{}", call.idx),
            index: call.idx,
            tool: clip_chars(tool, MAX_TOOL_NAME_CHARS),
            status: call.status.clone(),
            duration_ms: call.duration_ms,
        });
    }
    children
}

/// Bare `orbyn_code_run` or namespaced by Orbyn's MCP server (Claude's
/// `mcp__orbyn_engineering__` or Codex's `orbyn_engineering.`).
fn is_code_run_tool(name: &str) -> bool {
    let name = name.trim();
    if name == "orbyn_code_run" {
        return true;
    }
    let Some(prefix) = name.strip_suffix("orbyn_code_run") else {
        return false;
    };
    [
        "mcp__orbyn_engineering__",
        "orbyn_engineering.",
        "orbyn_engineering/",
        "mcp__orbyn-engineering__",
        "orbyn-engineering.",
        "orbyn-engineering/",
    ]
    .iter()
    .any(|namespace| prefix.ends_with(namespace))
}

/// The run id carried by a well-formed Code Mode reply, if the text is one.
fn reply_run_id(content: &str) -> Option<String> {
    let value: Value = serde_json::from_str(content).ok()?;
    let object = value.as_object()?;
    let status = object.get("status")?.as_str()?;
    if !matches!(status, "running" | "paused" | "completed" | "error") {
        return None;
    }
    let run_id = object.get("runId")?.as_str()?;
    valid_run_id(run_id).then(|| run_id.to_owned())
}

/// A resume call's `run_id` argument, if its accumulated arguments parse.
fn args_run_id(args: &str) -> Option<String> {
    let value: Value = serde_json::from_str(args).ok()?;
    let run_id = value.as_object()?.get("run_id")?.as_str()?;
    valid_run_id(run_id).then(|| run_id.to_owned())
}

fn valid_run_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn clip_chars(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        value.to_owned()
    } else {
        value.chars().take(max).collect()
    }
}

#[cfg(test)]
#[path = "tool_groups/tests.rs"]
mod tests;
