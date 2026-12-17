//! One task's ledger lines at rest (KC8): the audit rows a restart, a cancel or a re-run wrote with the task as their
//! target, read back oldest first. Only the actions in `TASK_LEDGER_ACTIONS` are read, so a row that holds anything
//! else about the task never leaves the store through this read.

use std::collections::BTreeMap;

use orbyn_contracts::AuditEvent;
use rusqlite::params_from_iter;

use super::{Store, audit_row};
use crate::error::Result;

/// The audit actions a task's ledger shows, each one a fixed kind in the contract.
pub const TASK_LEDGER_ACTIONS: [&str; 6] = [
    "crew.task.resumed",
    "crew.task.restart_stopped",
    "crew.task.downtime_excused",
    "crew.task.cancelled",
    "crew.task.rerun_checks_done",
    "crew.task.stop_retried",
];

impl Store {
    /// A page of one task's ledger rows, oldest first, and how many there are in all.
    pub fn crew_task_ledger(
        &self,
        task_id: &str,
        offset: u32,
        limit: u32,
    ) -> Result<(Vec<AuditEvent>, u32)> {
        let conn = self.reader();
        let marks = vec!["?"; TASK_LEDGER_ACTIONS.len()].join(", ");
        let filter = format!("target = ?1 AND action IN ({marks})");
        let mut args: Vec<String> = vec![task_id.to_owned()];
        args.extend(
            TASK_LEDGER_ACTIONS
                .iter()
                .map(|action| (*action).to_owned()),
        );
        let total: u32 = conn.query_row(
            &format!("SELECT COUNT(*) FROM audit_events WHERE {filter}"),
            params_from_iter(args.iter()),
            |row| row.get(0),
        )?;
        let mut statement = conn.prepare(&format!(
            "SELECT id, ts, actor, action, target, decision, source, thread_id, run_id, detail
             FROM audit_events WHERE {filter} ORDER BY id ASC LIMIT {limit} OFFSET {offset}"
        ))?;
        let rows = statement.query_map(params_from_iter(args.iter()), audit_row)?;
        Ok((rows.collect::<std::result::Result<_, _>>()?, total))
    }

    /// The latest persisted durable progress row for each task: the newest
    /// `crew.task.resumed` / `crew.task.restart_stopped` audit row whose detail carries a
    /// `last_progress` object. Read-only; tasks with no such row are absent, and a row without
    /// `last_progress` never hides an earlier one.
    pub fn crew_task_durable_progress(
        &self,
        task_ids: &[String],
    ) -> Result<BTreeMap<String, AuditEvent>> {
        let mut latest = BTreeMap::new();
        if task_ids.is_empty() {
            return Ok(latest);
        }
        let marks = vec!["?"; task_ids.len()].join(", ");
        let conn = self.reader();
        let mut statement = conn.prepare(&format!(
            "SELECT id, ts, actor, action, target, decision, source, thread_id, run_id, detail
             FROM audit_events
             WHERE target IN ({marks})
               AND action IN ('crew.task.resumed', 'crew.task.restart_stopped')
             ORDER BY id ASC"
        ))?;
        let rows = statement.query_map(params_from_iter(task_ids.iter()), audit_row)?;
        for row in rows {
            let event = row?;
            if event
                .detail
                .get("last_progress")
                .is_some_and(serde_json::Value::is_object)
            {
                latest.insert(event.target.clone(), event);
            }
        }
        Ok(latest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn audit(store: &Store, ts: &str, action: &str, target: &str, detail: &str) {
        store
            .writer()
            .execute(
                "INSERT INTO audit_events (ts, actor, action, target, decision, source, thread_id, run_id, detail)
                 VALUES (?1, 'service', ?2, ?3, NULL, 'test', 'lead', NULL, ?4)",
                rusqlite::params![ts, action, target, detail],
            )
            .unwrap();
    }

    #[test]
    fn durable_progress_keeps_the_latest_last_progress_row_per_task_and_skips_others() {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("orbyn.db"), "a").unwrap();
        audit(
            &store,
            "t1",
            "crew.task.resumed",
            "task-1",
            r#"{"round":1,"last_progress":{"state":"running","attempts":1}}"#,
        );
        audit(
            &store,
            "t2",
            "crew.task.resumed",
            "task-1",
            r#"{"round":2}"#,
        );
        audit(
            &store,
            "t3",
            "crew.task.restart_stopped",
            "task-1",
            r#"{"why":"already_resumed","unknown_writes":true,"last_progress":{"state":"needs_person","attempts":2}}"#,
        );
        audit(
            &store,
            "t4",
            "crew.task.cancelled",
            "task-1",
            r#"{"last_progress":{"state":"stopped"}}"#,
        );
        audit(
            &store,
            "t5",
            "crew.task.resumed",
            "task-2",
            r#"{"round":1}"#,
        );

        let found = store
            .crew_task_durable_progress(&["task-1".into(), "task-2".into()])
            .unwrap();
        assert_eq!(
            found.len(),
            1,
            "a task with no last_progress and a non-resume action stay absent"
        );
        let latest = &found["task-1"];
        assert_eq!(latest.action, "crew.task.restart_stopped");
        assert_eq!(
            latest.ts, "t3",
            "the newer resume row without last_progress does not hide the hold row"
        );
        assert_eq!(latest.detail["last_progress"]["state"], "needs_person");
        assert!(found.get("task-2").is_none());
    }
}
