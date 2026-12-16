//! Progress, repeated-call and quiet/stall monitoring over worker events.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{AgUiEvent, ThreadEvent};

use super::workers::non_empty;
use crate::util::parse_time;

/// The review points for a quiet or possibly stalled worker. Never a cancellation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct QuietPolicy {
    pub quiet_secs: i64,
    pub stall_secs: i64,
}

impl Default for QuietPolicy {
    fn default() -> Self {
        Self {
            quiet_secs: 5 * 60,
            stall_secs: 15 * 60,
        }
    }
}

/// What a worker's event history says about activity, progress and repeated calls.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProgressScan {
    /// The timestamp of the newest event of any kind.
    pub last_activity: Option<i64>,
    /// The timestamp of the newest meaningful progress: a distinct tool call, a changed plan, a
    /// text end, a run boundary, a non-noise custom event, or a background job ending.
    pub last_progress: Option<i64>,
    /// The longest run of consecutive identical normalized tool calls.
    pub repeat_peak: usize,
    /// The tool whose repeated calls set `repeat_peak`, when one did.
    pub repeat_tool: Option<String>,
    /// Background jobs still running on this thread.
    pub running_jobs: usize,
}

/// A worker's progress folded from its thread events. Repeated identical normalized tool calls
/// count as activity but not as progress; `ToolCallEnd` and `ToolCallResult` for one call count once.
pub(crate) fn scan_progress(events: &[ThreadEvent]) -> ProgressScan {
    let mut scan = ProgressScan::default();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut args: BTreeMap<String, String> = BTreeMap::new();
    let mut finalized: BTreeSet<String> = BTreeSet::new();
    let mut last_identity: Option<String> = None;
    let mut streak: usize = 0;
    let mut last_plan: Option<String> = None;
    let mut running_jobs: BTreeSet<String> = BTreeSet::new();
    for row in events {
        let ts = parse_time(&row.ts);
        if ts.is_some() {
            scan.last_activity = scan.last_activity.max(ts);
        }
        match &row.event {
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                names.insert(tool_call_id.clone(), tool_call_name.clone());
                args.entry(tool_call_id.clone()).or_default();
            }
            AgUiEvent::ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                args.entry(tool_call_id.clone())
                    .or_default()
                    .push_str(delta);
            }
            AgUiEvent::ToolCallEnd { tool_call_id }
            | AgUiEvent::ToolCallResult { tool_call_id, .. } => {
                if !finalized.insert(tool_call_id.clone()) {
                    continue;
                }
                let name = names.get(tool_call_id).cloned().unwrap_or_default();
                let raw = args.get(tool_call_id).cloned().unwrap_or_default();
                let normalized: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                let identity = format!("{name}|{normalized}");
                if last_identity.as_deref() == Some(identity.as_str()) {
                    streak += 1;
                } else {
                    last_identity = Some(identity);
                    streak = 1;
                }
                scan.repeat_peak = scan.repeat_peak.max(streak);
                if streak >= 3 {
                    scan.repeat_tool = Some(name);
                }
                if streak <= 1 {
                    scan.last_progress = scan.last_progress.max(ts);
                }
            }
            AgUiEvent::ActivitySnapshot {
                activity_type,
                content,
                ..
            } if activity_type == "plan" => {
                let text = content.to_string();
                if last_plan.as_deref() != Some(text.as_str()) {
                    last_plan = Some(text);
                    scan.last_progress = scan.last_progress.max(ts);
                }
            }
            AgUiEvent::TextMessageEnd { .. }
            | AgUiEvent::RunStarted { .. }
            | AgUiEvent::RunFinished { .. }
            | AgUiEvent::RunError { .. } => {
                scan.last_progress = scan.last_progress.max(ts);
            }
            AgUiEvent::Custom { name, value } => match name.as_str() {
                "background.task.started" => {
                    if let Some(id) = non_empty(value["taskId"].as_str()) {
                        running_jobs.insert(id.to_owned());
                    }
                }
                "background.task.ended" => {
                    if let Some(id) = non_empty(value["taskId"].as_str()) {
                        running_jobs.remove(id);
                    }
                    scan.last_progress = scan.last_progress.max(ts);
                }
                "background.task.progress" | "tool.heartbeat" | "context.compacting" => {}
                _ => {
                    scan.last_progress = scan.last_progress.max(ts);
                }
            },
            _ => {}
        }
    }
    scan.running_jobs = running_jobs.len();
    scan
}

/// The monitoring notice a worker's progress warrants, if any. A repeated call loop is reported
/// once as `repeat_calls` (activity without progress); otherwise elapsed silence crosses the
/// quiet and possible-stall review points. Nothing here cancels or retries work.
pub(crate) fn notice_of_progress(
    scan: &ProgressScan,
    last_progress: i64,
    now: i64,
    policy: QuietPolicy,
) -> Option<(&'static str, String)> {
    if scan.repeat_peak >= 3 {
        let tool = scan.repeat_tool.as_deref().unwrap_or("a tool call");
        return Some((
            "repeat_calls",
            format!(
                "Repeated identical {tool} calls ({}) are activity without progress.",
                scan.repeat_peak
            ),
        ));
    }
    let idle = now.saturating_sub(last_progress).max(0);
    let minutes = idle / 60;
    if idle >= policy.stall_secs {
        return Some((
            "possible_stall",
            format!("No meaningful result, changed artifact or check progress for {minutes} min."),
        ));
    }
    if idle >= policy.quiet_secs {
        return Some((
            "stuck_quiet",
            format!("No meaningful result, changed artifact or check progress for {minutes} min."),
        ));
    }
    None
}
/// What a worker's own local plan looks like around its latest completed compaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PlanHealth {
    /// The engine reported no local plan at all: context telemetry is unavailable, not lost.
    Unavailable,
    /// The last plan survived the latest compaction unchanged, or no completed compaction exists.
    Intact,
    /// The worker reported a different plan after the compaction: an intentional edit.
    Edited,
    /// A plan existed before the latest completed compaction, the worker made progress after it,
    /// and no plan was reported again. Confirmed loss (the worker's own plan, never the Chief's).
    Lost { unfinished: Option<usize> },
    /// Compaction settled but the worker has not shown further progress yet; not called lost.
    Unknown,
}

fn plan_item_statuses(content: &serde_json::Value) -> Vec<Option<String>> {
    let raw = content
        .as_array()
        .or_else(|| content.get("steps").and_then(serde_json::Value::as_array))
        .or_else(|| content.get("entries").and_then(serde_json::Value::as_array))
        .or_else(|| content.get("items").and_then(serde_json::Value::as_array));
    let Some(items) = raw else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            if item.is_string() {
                return Some(None);
            }
            let text = item
                .get("title")
                .or_else(|| item.get("text"))
                .or_else(|| item.get("content"))
                .or_else(|| item.get("description"))
                .and_then(serde_json::Value::as_str);
            text.map(|_| {
                item.get("status")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            })
        })
        .collect()
}

fn unfinished_items(content: &serde_json::Value) -> Option<usize> {
    let statuses = plan_item_statuses(content);
    if statuses.is_empty() {
        return None;
    }
    Some(
        statuses
            .iter()
            .filter(|status| {
                !matches!(
                    status.as_deref().map(str::to_ascii_lowercase).as_deref(),
                    Some("completed" | "done" | "cancelled" | "canceled" | "skipped")
                )
            })
            .count(),
    )
}

/// Whether an event after a compaction shows the worker moved on: a distinct tool result/end, a
/// text end, a run boundary, a plan snapshot, a background job ending, or another meaningful event.
fn progress_event(event: &AgUiEvent) -> bool {
    match event {
        AgUiEvent::ToolCallEnd { .. }
        | AgUiEvent::ToolCallResult { .. }
        | AgUiEvent::TextMessageEnd { .. }
        | AgUiEvent::ActivitySnapshot { .. }
        | AgUiEvent::RunStarted { .. }
        | AgUiEvent::RunFinished { .. }
        | AgUiEvent::RunError { .. } => true,
        AgUiEvent::Custom { name, .. } => !matches!(
            name.as_str(),
            "tool.heartbeat"
                | "background.task.progress"
                | "context.compacting"
                | "context.compacted"
        ),
        _ => false,
    }
}

/// Classify a worker's own plan around its latest completed `context.compacted` checkpoint.
/// Only the worker's own plan snapshots count; the Chief's checklist, an injected context record
/// or a retried tool output is never treated as the worker's plan.
pub(crate) fn classify_worker_plan(events: &[ThreadEvent]) -> PlanHealth {
    let mut plans: Vec<(usize, serde_json::Value)> = Vec::new();
    let mut last_compaction: Option<usize> = None;
    for (index, row) in events.iter().enumerate() {
        match &row.event {
            AgUiEvent::ActivitySnapshot {
                activity_type,
                content,
                ..
            } if activity_type == "plan" => {
                // Every plan snapshot is kept: a re-reported identical plan after a compaction
                // proves the plan survived, even though the content matches the older snapshot.
                plans.push((index, content.clone()));
            }
            AgUiEvent::Custom { name, .. } if name == "context.compacted" => {
                last_compaction = Some(index);
            }
            _ => {}
        }
    }
    if plans.is_empty() {
        return PlanHealth::Unavailable;
    }
    let Some(compaction) = last_compaction else {
        return PlanHealth::Intact;
    };
    let before = plans.iter().rev().find(|(index, _)| *index < compaction);
    let after = plans.iter().rev().find(|(index, _)| *index > compaction);
    match (before, after) {
        (Some((_, old)), Some((_, new))) => {
            if old == new {
                PlanHealth::Intact
            } else {
                PlanHealth::Edited
            }
        }
        (None, Some(_)) => PlanHealth::Intact,
        (Some((_, old)), None) => {
            if events
                .iter()
                .skip(compaction + 1)
                .any(|row| progress_event(&row.event))
            {
                PlanHealth::Lost {
                    unfinished: unfinished_items(old),
                }
            } else {
                PlanHealth::Unknown
            }
        }
        (None, None) => PlanHealth::Unknown,
    }
}
