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
