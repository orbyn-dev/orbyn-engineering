//! One task's ledger lines (KC8), for the Report page: the resume, the stop after a second death, the excused off
//! time, a cancel, a re-run of the checks and a restart of a stopped task, oldest first. Read only. A line is a kind, a
//! time and at most one number or one fixed word; the audit row's actor, thread, run, worker name and any text stay in
//! the store.

use orbyn_contracts::{AuditEvent, CrewTaskLedger, CrewTaskLedgerKind, CrewTaskLedgerLine};

use crate::app::Core;
use crate::crew::{Page, valid_id};
use crate::error::{CoreError, Result};

/// The fixed words a stop row may carry as its reason. Anything else is dropped, never passed on.
const STOP_WORDS: [&str; 5] = [
    "already_resumed",
    "reviewer",
    "not_resumable",
    "send_failed",
    "uncertain_tool_effects",
];

impl Core {
    /// One page of a task's ledger lines, oldest first. An unknown task is not found.
    pub fn crew_task_ledger(&self, task_id: &str, page: Page) -> Result<CrewTaskLedger> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        if self.store.crew_task(task_id)?.is_none() {
            return Err(CoreError::NotFound("task".into()));
        }
        let (rows, total) = self
            .store
            .crew_task_ledger(task_id, page.offset, page.limit)?;
        Ok(CrewTaskLedger {
            task_id: task_id.to_owned(),
            lines: rows.into_iter().filter_map(line).collect(),
            total,
            next_offset: page.next(total as usize),
        })
    }
}

fn line(row: AuditEvent) -> Option<CrewTaskLedgerLine> {
    let kind = match row.action.as_str() {
        "crew.task.resumed" => CrewTaskLedgerKind::Resumed,
        "crew.task.restart_stopped" => CrewTaskLedgerKind::RestartStopped,
        "crew.task.downtime_excused" => CrewTaskLedgerKind::DowntimeExcused,
        "crew.task.cancelled" => CrewTaskLedgerKind::Cancelled,
        "crew.task.rerun_checks_done" => CrewTaskLedgerKind::RerunChecksDone,
        "crew.task.stop_retried" => CrewTaskLedgerKind::StopRetried,
        _ => return None,
    };
    let number = |name: &str| {
        row.detail
            .get(name)
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let why = (kind == CrewTaskLedgerKind::RestartStopped)
        .then(|| row.detail.get("why").and_then(serde_json::Value::as_str))
        .flatten()
        .filter(|word| STOP_WORDS.contains(word))
        .map(str::to_owned);
    Some(CrewTaskLedgerLine {
        id: row.id,
        at: row.ts,
        round: (kind == CrewTaskLedgerKind::Resumed)
            .then(|| number("round"))
            .flatten(),
        secs: (kind == CrewTaskLedgerKind::DowntimeExcused)
            .then(|| number("secs"))
            .flatten(),
        why,
        kind,
    })
}
