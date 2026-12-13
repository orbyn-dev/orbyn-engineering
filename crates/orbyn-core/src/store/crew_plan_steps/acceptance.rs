//! Acknowledgment is an append-only fact about one worker run. It changes no authority.
use orbyn_contracts::{CrewPlanStepRef, RunState};
use rusqlite::{OptionalExtension, Transaction, params};

use super::{AuditRecord, CoreError, Result, Store, guard_active, insert_audit, selected};

impl Store {
    // A driver may discover tools during startup. Acknowledgment itself requires a start receipt.
    pub(crate) fn offers_crew_step_acceptance(
        &self,
        worker: &str,
        run: &str,
        project: &str,
    ) -> Result<bool> {
        let reader = self.reader();
        let tx = reader.unchecked_transaction()?;
        Ok(self
            .crew_step_recipient(&tx, worker, run, project)?
            .is_some())
    }

    fn crew_step_recipient(
        &self,
        tx: &Transaction<'_>,
        worker: &str,
        run: &str,
        project: &str,
    ) -> Result<Option<(String, bool)>> {
        let binding = tx
            .query_row(
                "SELECT s.task_id, s.source_thread_id, s.plan_id, s.revision, s.step_id,
                    t.state = 'running' AND s.started_at IS NOT NULL
             FROM crew_plan_steps s
             JOIN crew_tasks t ON t.id = s.task_id AND t.state IN ('routed', 'running')
             JOIN crew_runs c ON c.task_id = t.id AND c.lead_thread_id = t.crew_id
                 AND c.worker_thread_id = s.worker_thread_id
             JOIN runs r ON r.id = s.claimed_run_id AND r.thread_id = s.worker_thread_id
             JOIN threads w ON w.id = s.worker_thread_id AND w.project_id = s.project_id
             JOIN threads l ON l.id = t.crew_id AND l.project_id = s.project_id
             JOIN threads src ON src.id = s.source_thread_id AND src.project_id = s.project_id
             JOIN projects p ON p.id = s.project_id AND p.trusted AND p.removed_at IS NULL
             WHERE s.worker_thread_id = ?1 AND s.claimed_run_id = ?2 AND s.project_id = ?3
               AND s.claimed_at IS NOT NULL
               AND NOT r.stop_requested AND r.ended_at IS NULL
               AND w.removed_project_name IS NULL AND l.removed_project_name IS NULL
               AND src.removed_project_name IS NULL AND src.archived_at IS NULL
               AND EXISTS (SELECT 1 FROM audit_events a WHERE a.thread_id = t.crew_id
                   AND a.target = t.id AND a.action = 'crew.plan_step.assigned'
                   AND a.actor = 'user' AND a.source = 'user')
               AND NOT EXISTS (SELECT 1 FROM audit_events a WHERE a.target = t.id
                   AND a.action = 'crew.task.cancel')",
                params![worker, run, project],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        CrewPlanStepRef {
                            source_thread_id: row.get(1)?,
                            plan_id: row.get(2)?,
                            revision: row.get(3)?,
                            step_id: row.get(4)?,
                        },
                        row.get::<_, bool>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((task, reference, started)) = binding else {
            return Ok(None);
        };
        let guard = guard_active(tx, &self.epoch, run)?;
        if guard.thread_id != worker
            || !matches!(
                guard.state,
                RunState::Starting | RunState::Running | RunState::AwaitingApproval
            )
        {
            return Ok(None);
        }
        selected(tx, project, &reference)?;
        // delegate_then can launch MCP before the task moves from routed to running.
        Ok(Some((task, started && guard.state != RunState::Starting)))
    }

    pub(crate) fn accept_crew_plan_step(
        &self,
        task: &str,
        worker: &str,
        run: &str,
        project: &str,
    ) -> Result<String> {
        self.commit(|tx, _| {
            let Some((_, started)) = self.crew_step_recipient(tx, worker, run, project)?
                .filter(|(bound, _)| bound == task) else {
                return Err(CoreError::SessionPlanConflict);
            };
            if !started {
                return Err(CoreError::CrewTaskBusy(
                    "The worker is still starting. Please retry crew_accept_step once the task is running.".into(),
                ));
            }
            // Validate before replaying a receipt so revocation takes effect immediately.
            let existing: Option<String> = tx.query_row(
                "SELECT ts FROM audit_events WHERE thread_id = ?1 AND run_id = ?2 AND target = ?3
                 AND action = 'crew.plan_step.accepted' AND actor = 'worker' AND source = 'crew_accept_step'
                 ORDER BY id LIMIT 1",
                params![worker, run, task], |row| row.get(0),
            ).optional()?;
            if let Some(timestamp) = existing {
                return Ok(timestamp);
            }
            let id = insert_audit(tx, &AuditRecord {
                actor: "worker".into(),
                action: "crew.plan_step.accepted".into(),
                target: task.into(),
                decision: None,
                source: "crew_accept_step".into(),
                thread_id: Some(worker.into()),
                run_id: Some(run.into()),
                detail: serde_json::Value::Null,
            })?;
            Ok(tx.query_row("SELECT ts FROM audit_events WHERE id = ?1", [id], |row| row.get(0))?)
        })
    }
}
