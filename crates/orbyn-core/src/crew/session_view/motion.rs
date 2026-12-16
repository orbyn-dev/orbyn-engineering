//! Session/motion extras for workers: their own local plan, failure event id and verified result.
//! Everything here reads the worker's own thread events or the goal's own attempts; the Chief's
//! checklist and tool output are never treated as the worker's plan.

use std::collections::BTreeMap;

use orbyn_contracts::{AgUiEvent, CrewGoal, CrewGoalAttempt, SessionPlanItem, ThreadEvent};

use crate::util::parse_time;

/// The worker's last reported local plan and latest failure marker.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct WorkerMotion {
    pub plan: Vec<SessionPlanItem>,
    pub plan_revision: Option<u32>,
    pub plan_updated_at: Option<String>,
    pub failure_event_id: Option<String>,
}

/// Plan items from one `ACTIVITY_SNAPSHOT` plan content, in source order, capped at 30 items and
/// 200 characters each. An empty or unparseable content yields no items.
fn worker_plan_items(content: &serde_json::Value) -> Vec<SessionPlanItem> {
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
            let (text, status) = if let Some(text) = item.as_str() {
                (text, None)
            } else {
                let text = item
                    .get("title")
                    .or_else(|| item.get("text"))
                    .or_else(|| item.get("content"))
                    .or_else(|| item.get("description"))
                    .and_then(serde_json::Value::as_str)?;
                (
                    text,
                    item.get("status")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned),
                )
            };
            let text = text.trim();
            (!text.is_empty()).then(|| SessionPlanItem {
                text: text.chars().take(200).collect(),
                status,
            })
        })
        .take(30)
        .collect()
}

/// Scans a worker's events for its own plan snapshots and its latest failure marker.
pub(super) fn worker_motion(worker: &str, events: &[ThreadEvent]) -> WorkerMotion {
    let mut motion = WorkerMotion::default();
    let mut snapshots = 0u32;
    for row in events {
        match &row.event {
            AgUiEvent::ActivitySnapshot {
                activity_type,
                content,
                ..
            } if activity_type == "plan" => {
                let items = worker_plan_items(content);
                if !items.is_empty() {
                    snapshots += 1;
                    motion.plan = items;
                    motion.plan_updated_at = Some(row.ts.clone());
                }
            }
            AgUiEvent::RunError { .. } => {
                motion.failure_event_id = Some(format!("{worker}:{}", row.seq));
            }
            AgUiEvent::Custom { name, value } if name == "crew.bot_result" => {
                let failed = value.get("error").is_some_and(|error| {
                    !error.is_null() && error.as_str().is_none_or(|text| !text.trim().is_empty())
                });
                if failed {
                    motion.failure_event_id = Some(format!("{worker}:{}", row.seq));
                }
            }
            _ => {}
        }
    }
    if snapshots > 0 {
        motion.plan_revision = Some(snapshots);
    }
    motion
}

fn attempt_end(attempt: &CrewGoalAttempt) -> Option<i64> {
    parse_time(
        attempt
            .ended_at
            .as_deref()
            .unwrap_or(attempt.queued_at.as_str()),
    )
}

/// The candidate revision verified by a passing check or review for the current writers. The
/// latest succeeded writer head wins; the goal baseline is the fallback when no writer head was
/// recorded. A live writer or a later writer revision withholds every older pass.
pub(super) fn verified_candidates(goal: &CrewGoal) -> BTreeMap<String, String> {
    let kinds: BTreeMap<&str, &str> = goal
        .plan
        .steps
        .iter()
        .map(|step| (step.id.as_str(), step.kind.as_str()))
        .collect();
    let writers: Vec<&CrewGoalAttempt> = goal
        .attempts
        .iter()
        .filter(|attempt| {
            kinds.get(attempt.step_id.as_str()) == Some(&"work") && attempt.superseded_at.is_none()
        })
        .collect();
    if writers
        .iter()
        .any(|attempt| matches!(attempt.state.as_str(), "queued" | "running"))
    {
        return BTreeMap::new();
    }
    let latest_writer_end = writers
        .iter()
        .filter_map(|attempt| attempt_end(attempt))
        .max();
    let candidate = writers
        .iter()
        .filter(|attempt| attempt.state == "succeeded" && attempt.writer_head.is_some())
        .max_by_key(|attempt| attempt_end(attempt).unwrap_or(i64::MIN))
        .and_then(|attempt| attempt.writer_head.clone())
        .or_else(|| (!goal.baseline_head.trim().is_empty()).then(|| goal.baseline_head.clone()));
    let mut out = BTreeMap::new();
    for attempt in &goal.attempts {
        let kind = kinds.get(attempt.step_id.as_str()).copied().unwrap_or("");
        if !matches!(kind, "check" | "review")
            || attempt.state != "succeeded"
            || attempt.superseded_at.is_some()
        {
            continue;
        }
        if let (Some(latest), Some(end)) = (latest_writer_end, attempt_end(attempt))
            && end < latest
        {
            continue;
        }
        if let Some(candidate) = &candidate {
            out.insert(attempt.task_id.clone(), candidate.clone());
        }
    }
    out
}

/// Which attempt of its step `task_id` is, counting every attempt of that step in order.
pub(super) fn attempt_number(goal: &CrewGoal, task_id: &str) -> Option<u32> {
    let target = goal
        .attempts
        .iter()
        .find(|attempt| attempt.task_id == task_id)?;
    let mut number = 0u32;
    for attempt in &goal.attempts {
        if attempt.step_id == target.step_id {
            number += 1;
        }
        if attempt.task_id == target.task_id {
            return Some(number);
        }
    }
    None
}

/// Elapsed seconds for an attempt: started to ended for a settled one, started to now for a live
/// one. Absent until a start time is recorded.
pub(super) fn elapsed_secs(attempt: &CrewGoalAttempt, now: i64) -> Option<u64> {
    let start = parse_time(attempt.started_at.as_deref()?)?;
    let end = match attempt.state.as_str() {
        "succeeded" | "failed" | "cancelled" | "interrupted" => attempt
            .ended_at
            .as_deref()
            .and_then(parse_time)
            .unwrap_or(now),
        _ => now,
    };
    Some(end.saturating_sub(start).max(0) as u64)
}
