//! S10 durable progress for the session view: read the last persisted `last_progress` a
//! resume/hold audit row recorded, and attach it to the shared task and its worker.

use std::collections::BTreeMap;

use orbyn_contracts::{
    AuditEvent, SessionDurableProgress, SessionProgressCheckpoint, SessionTask, SessionWorker,
};

use crate::app::Core;

fn text(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn checkpoint(value: Option<&serde_json::Value>) -> Option<SessionProgressCheckpoint> {
    let value = value?.as_object()?;
    let state = text(&serde_json::Value::Object(value.clone()), "state")?;
    let requested_at = text(&serde_json::Value::Object(value.clone()), "requested_at")?;
    let object = serde_json::Value::Object(value.clone());
    Some(SessionProgressCheckpoint {
        state,
        requested_at,
        acknowledged_at: text(&object, "acknowledged_at"),
        acknowledged_by: text(&object, "acknowledged_by"),
    })
}

/// One stored resume/hold audit row as durable progress. A row with no `last_progress` object
/// or no row time yields nothing; no field is guessed.
pub(super) fn from_audit(event: &AuditEvent) -> Option<SessionDurableProgress> {
    let at = event.ts.trim();
    if at.is_empty() {
        return None;
    }
    let last = event.detail.get("last_progress")?;
    if !last.is_object() {
        return None;
    }
    let hold = event.action == "crew.task.restart_stopped";
    Some(SessionDurableProgress {
        at: at.to_owned(),
        source: event.action.clone(),
        state: text(last, "state"),
        attempts: last
            .get("attempts")
            .and_then(serde_json::Value::as_u64)
            .and_then(|count| u32::try_from(count).ok()),
        last_event_at: text(last, "last_event_at"),
        summary: text(last, "last_report"),
        checkpoint: checkpoint(last.get("checkpoint")),
        reason: hold.then(|| text(&event.detail, "why")).flatten(),
        unknown_writes: hold
            .then(|| {
                event
                    .detail
                    .get("unknown_writes")
                    .and_then(serde_json::Value::as_bool)
            })
            .flatten(),
    })
}

/// Attach the latest durable progress to each shared task and its linked worker. Workers map
/// by their task id, or by the task whose worker thread they are when no task id was recorded.
pub(super) fn apply(
    core: &Core,
    workers: &mut [SessionWorker],
    tasks: &mut [SessionTask],
    task_workers: &BTreeMap<String, String>,
) {
    let ids: Vec<String> = tasks.iter().map(|task| task.id.clone()).collect();
    let Ok(audits) = core.store.crew_task_durable_progress(&ids) else {
        return;
    };
    let progress: BTreeMap<String, SessionDurableProgress> = audits
        .iter()
        .filter_map(|(task_id, event)| {
            from_audit(event).map(|progress| (task_id.clone(), progress))
        })
        .collect();
    for task in tasks.iter_mut() {
        if let Some(record) = progress.get(&task.id) {
            task.progress = Some(record.clone());
        }
    }
    for worker in workers.iter_mut() {
        let task_id = worker.task_id.clone().or_else(|| {
            let thread = worker.worker_thread_id.as_deref()?;
            task_workers
                .iter()
                .find(|(_, worker_thread)| worker_thread.as_str() == thread)
                .map(|(task_id, _)| task_id.clone())
        });
        if let Some(record) = task_id.as_deref().and_then(|id| progress.get(id)) {
            worker.progress = Some(record.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::AuditEvent;
    use serde_json::json;

    use super::*;

    fn row(action: &str, detail: serde_json::Value) -> AuditEvent {
        AuditEvent {
            id: 1,
            ts: "2026-12-17T01:02:03Z".into(),
            actor: "service".into(),
            action: action.into(),
            target: "task-1".into(),
            decision: None,
            source: "test".into(),
            thread_id: Some("lead".into()),
            run_id: None,
            detail,
        }
    }

    #[test]
    fn a_resume_row_carries_the_persisted_snapshot_without_hold_fields() {
        let progress = from_audit(&row(
            "crew.task.resumed",
            json!({
                "round": 2,
                "last_progress": {
                    "state": "running",
                    "attempts": 2,
                    "last_event_at": "2026-12-17T01:00:00Z",
                    "last_report": "  12 of 20 audit rows written  ",
                    "checkpoint": {
                        "state": "acknowledged",
                        "requested_at": "2026-12-17T00:55:00Z",
                        "acknowledged_at": "2026-12-17T00:56:00Z",
                        "acknowledged_by": "report"
                    }
                }
            }),
        ))
        .expect("durable progress");
        assert_eq!(progress.at, "2026-12-17T01:02:03Z");
        assert_eq!(progress.source, "crew.task.resumed");
        assert_eq!(progress.state.as_deref(), Some("running"));
        assert_eq!(progress.attempts, Some(2));
        assert_eq!(
            progress.last_event_at.as_deref(),
            Some("2026-12-17T01:00:00Z")
        );
        assert_eq!(
            progress.summary.as_deref(),
            Some("12 of 20 audit rows written")
        );
        let checkpoint = progress.checkpoint.expect("checkpoint");
        assert_eq!(checkpoint.state, "acknowledged");
        assert_eq!(checkpoint.acknowledged_by.as_deref(), Some("report"));
        assert!(progress.reason.is_none(), "a resume row has no hold reason");
        assert!(progress.unknown_writes.is_none());
    }

    #[test]
    fn a_hold_row_carries_why_and_unknown_writes_and_missing_fields_stay_absent() {
        let progress = from_audit(&row(
            "crew.task.restart_stopped",
            json!({
                "why": "uncertain_tool_effects",
                "unknown_writes": true,
                "last_progress": { "state": "needs_person", "attempts": 3 }
            }),
        ))
        .expect("durable progress");
        assert_eq!(progress.source, "crew.task.restart_stopped");
        assert_eq!(progress.reason.as_deref(), Some("uncertain_tool_effects"));
        assert_eq!(progress.unknown_writes, Some(true));
        assert!(progress.summary.is_none());
        assert!(progress.last_event_at.is_none());
        assert!(progress.checkpoint.is_none());
    }

    #[test]
    fn rows_without_a_last_progress_object_or_row_time_are_not_invented() {
        assert!(from_audit(&row("crew.task.resumed", json!({ "round": 1 }))).is_none());
        assert!(
            from_audit(&row(
                "crew.task.resumed",
                json!({ "last_progress": "text" })
            ))
            .is_none()
        );
        let mut empty_time = row(
            "crew.task.resumed",
            json!({ "last_progress": { "state": "running" } }),
        );
        empty_time.ts.clear();
        assert!(from_audit(&empty_time).is_none());
        let blank = from_audit(&row(
            "crew.task.resumed",
            json!({ "last_progress": { "state": "  ", "last_report": "  " } }),
        ))
        .expect("row has a time and an object");
        assert!(blank.state.is_none(), "blank state is absent, not empty");
        assert!(blank.summary.is_none(), "blank report is absent, not empty");
    }
}
