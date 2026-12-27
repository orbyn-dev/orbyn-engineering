//! Claude Code's own background workflows (its `Workflow` tool). The tool result
//! names the task the CLI runs in the background and the script it runs; the CLI
//! then reports the task's end with `task_notification`. Observed on Claude Code
//! 2.1.318: the turn's `result` arrives while the workflow still runs, a finished
//! workflow starts a follow-up turn, and a `stop_task` control request ends it
//! with status `stopped` and no follow-up turn.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::super::{EngineEvent, ItemRecord, RunControl, workflow_item_id};
use super::events::{StreamMapper, text_of};

const TASK_TYPE: &str = "local_workflow";
/// Control request ids the driver sends to stop a workflow start with this.
const STOP_PREFIX: &str = "orbyn-stop-";
/// Distinct from `STOP_PREFIX` so a task-stop refusal is not mapped as `workflow.stop_failed`.
const TASK_STOP_PREFIX: &str = "orbyn-task-stop-";

struct ActiveRun {
    thread_id: String,
    control: mpsc::UnboundedSender<RunControl>,
    live_tasks: Arc<Mutex<HashSet<String>>>,
}

static ACTIVE_RUNS: LazyLock<Mutex<HashMap<u64, ActiveRun>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_ACTIVE_RUN_ID: AtomicU64 = AtomicU64::new(1);

pub(super) struct ActiveRunGuard(u64);

impl Drop for ActiveRunGuard {
    fn drop(&mut self) {
        ACTIVE_RUNS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
}

pub(super) fn register_active_run(
    thread_id: &str,
    control: mpsc::UnboundedSender<RunControl>,
) -> (Arc<Mutex<HashSet<String>>>, ActiveRunGuard) {
    let id = NEXT_ACTIVE_RUN_ID.fetch_add(1, Ordering::Relaxed);
    let live_tasks = Arc::new(Mutex::new(HashSet::new()));
    let entry = ActiveRun {
        thread_id: thread_id.to_owned(),
        control,
        live_tasks: live_tasks.clone(),
    };
    ACTIVE_RUNS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(id, entry);
    (live_tasks, ActiveRunGuard(id))
}

fn find_live_run(thread_id: &str, task_id: &str) -> Option<mpsc::UnboundedSender<RunControl>> {
    let active = ACTIVE_RUNS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    active.values().find_map(|run| {
        let has = run.thread_id == thread_id
            && run
                .live_tasks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains(task_id);
        has.then(|| run.control.clone())
    })
}

/// Routes a background task stop request for `thread_id` / `task_id` through the active
/// native Claude CLI run's `RunControl::StopTask` channel without requiring `HostHub`.
pub(crate) fn stop_background_task(thread_id: &str, task_id: &str) -> bool {
    find_live_run(thread_id, task_id).is_some_and(|tx| {
        tx.send(RunControl::StopTask {
            task_id: task_id.to_owned(),
        })
        .is_ok()
    })
}

#[cfg(all(test, unix))]
pub(crate) fn has_live_task_for_test(thread_id: &str, task_id: &str) -> bool {
    find_live_run(thread_id, task_id).is_some()
}

pub(super) fn active_task_ids(mapper: &StreamMapper) -> HashSet<String> {
    mapper
        .background
        .keys()
        .cloned()
        .chain(mapper.workflows.task_ids().map(str::to_owned))
        .collect()
}

pub(super) fn stop_task_request(mapper: &StreamMapper, task_id: &str) -> Option<String> {
    (mapper.background.contains_key(task_id) || mapper.workflows.has_task_id(task_id)).then(|| {
        json!({
            "type": "control_request",
            "request_id": format!("{TASK_STOP_PREFIX}{task_id}"),
            "request": { "subtype": "stop_task", "task_id": task_id },
        })
        .to_string()
    })
}

#[derive(Clone, Debug)]
struct Task {
    tool_call_id: String,
    task_id: String,
    name: Option<String>,
    script_path: Option<String>,
}

/// The workflows this run launched that are still running.
#[derive(Default)]
pub struct Workflows {
    running: HashMap<String, Task>,
}

impl Workflows {
    pub fn is_empty(&self) -> bool {
        self.running.is_empty()
    }

    pub fn has_task_id(&self, task_id: &str) -> bool {
        self.running.values().any(|task| task.task_id == task_id)
    }

    pub fn task_ids(&self) -> impl Iterator<Item = &str> {
        self.running.values().map(|task| task.task_id.as_str())
    }

    /// A top-level tool result that launched a workflow.
    pub fn launched(&mut self, frame: &Value) -> Vec<EngineEvent> {
        let Some(result) = frame.get("tool_use_result") else {
            return Vec::new();
        };
        if text_of(result, "taskType").as_deref() != Some(TASK_TYPE)
            || text_of(result, "status").as_deref() != Some("async_launched")
        {
            return Vec::new();
        }
        let Some(task_id) = text_of(result, "taskId") else {
            return Vec::new();
        };
        let tool_call_id = frame
            .pointer("/message/content")
            .and_then(Value::as_array)
            .and_then(|content| {
                content.iter().find_map(|block| {
                    (block.get("type").and_then(Value::as_str) == Some("tool_result"))
                        .then(|| text_of(block, "tool_use_id"))
                        .flatten()
                })
            });
        let Some(tool_call_id) = tool_call_id else {
            return Vec::new();
        };
        let task = Task {
            tool_call_id: tool_call_id.clone(),
            task_id,
            name: text_of(result, "workflowName"),
            script_path: text_of(result, "scriptPath"),
        };
        let events = state_events(&task, "running");
        self.running.insert(tool_call_id, task);
        events
    }

    /// A `task_notification`, or a `task_updated` that ends a task.
    pub fn system(&mut self, frame: &Value) -> Vec<EngineEvent> {
        let status = match frame.get("subtype").and_then(Value::as_str) {
            Some("task_notification") => text_of(frame, "status"),
            Some("task_updated") => frame
                .pointer("/patch/status")
                .and_then(Value::as_str)
                .map(str::to_owned),
            _ => None,
        };
        let state = match status.as_deref() {
            Some("completed") => "completed",
            Some("failed") => "failed",
            Some("stopped" | "killed") => "stopped",
            _ => return Vec::new(),
        };
        let Some(task_id) = text_of(frame, "task_id") else {
            return Vec::new();
        };
        let Some(tool) = self
            .running
            .iter()
            .find(|(_, task)| task.task_id == task_id)
            .map(|(tool, _)| tool.clone())
        else {
            return Vec::new();
        };
        let Some(task) = self.running.remove(&tool) else {
            return Vec::new();
        };
        state_events(&task, state)
    }

    /// Every workflow still running when the run ends goes with the CLI, so each
    /// is reported stopped rather than left running.
    pub fn end_all(&mut self) -> Vec<EngineEvent> {
        let mut ended: Vec<Task> = self.running.drain().map(|(_, task)| task).collect();
        ended.sort_by(|a, b| a.tool_call_id.cmp(&b.tool_call_id));
        ended
            .iter()
            .flat_map(|task| state_events(task, "stopped"))
            .collect()
    }

    /// A stop that reached the driver after the workflow had already ended.
    pub fn already_ended(tool_call_id: &str) -> EngineEvent {
        AgUiEvent::Custom {
            name: "workflow.stop_failed".into(),
            value: json!({
                "toolCallId": tool_call_id,
                "message": "The workflow had already ended.",
            }),
        }
        .into()
    }

    /// The control request that stops the workflow this tool call launched, while
    /// it runs.
    pub fn stop_request(&self, tool_call_id: &str) -> Option<String> {
        let task = self.running.get(tool_call_id)?;
        Some(
            json!({
                "type": "control_request",
                "request_id": format!("{STOP_PREFIX}{tool_call_id}"),
                "request": { "subtype": "stop_task", "task_id": task.task_id },
            })
            .to_string(),
        )
    }

    /// The CLI's answer to a stop. Only a refusal is shown; the task's end
    /// arrives on its own.
    pub fn control_response(frame: &Value) -> Vec<EngineEvent> {
        let Some(response) = frame.get("response") else {
            return Vec::new();
        };
        let Some(tool_call_id) = response
            .get("request_id")
            .and_then(Value::as_str)
            .and_then(|id| id.strip_prefix(STOP_PREFIX))
        else {
            return Vec::new();
        };
        if response.get("subtype").and_then(Value::as_str) != Some("error") {
            return Vec::new();
        }
        vec![
            AgUiEvent::Custom {
                name: "workflow.stop_failed".into(),
                value: json!({
                    "toolCallId": tool_call_id,
                    "message": "Claude Code did not stop the workflow.",
                }),
            }
            .into(),
        ]
    }
}

fn state_events(task: &Task, state: &str) -> Vec<EngineEvent> {
    vec![
        EngineEvent::Item(ItemRecord {
            id: workflow_item_id(&task.tool_call_id),
            kind: "workflow".into(),
            raw: json!({
                "toolCallId": task.tool_call_id,
                "taskId": task.task_id,
                "name": task.name,
                "scriptPath": task.script_path,
                "state": state,
            }),
            exit_code: None,
        }),
        AgUiEvent::Custom {
            name: "workflow.state".into(),
            value: json!({
                "toolCallId": task.tool_call_id,
                "name": task.name,
                "state": state,
            }),
        }
        .into(),
    ]
}
