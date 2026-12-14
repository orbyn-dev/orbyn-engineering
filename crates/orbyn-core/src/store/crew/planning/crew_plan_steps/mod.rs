//! A person may assign one exact revision and step to a formal Crew task.
//! Never materialize the source document or constraints in a brief or audit row.
mod acceptance;

use orbyn_contracts::{CrewPlanStepRef, SessionPlanAssignment};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use super::{AuditRecord, CrewTask, Store, insert_audit, runs::guard_active, session_plan::latest};
use crate::error::{CoreError, Result};
use crate::util::now;

fn selected(conn: &Connection, project: &str, reference: &CrewPlanStepRef) -> Result<Value> {
    let (source_project, state) = latest(conn, &reference.source_thread_id)?;
    if source_project != project {
        return Err(CoreError::NotFound("session plan".into()));
    }
    let plan = state
        .plan
        .filter(|p| p.id == reference.plan_id && state.revision == reference.revision)
        .ok_or(CoreError::SessionPlanConflict)?;
    // Preview, task insertion and the one-shot dispatch claim all use this gate.
    // The worker receives no prerequisite titles, IDs or source document.
    let dependencies = super::session_plan_prerequisites(&plan)?;
    let (index, step) = plan
        .steps
        .iter()
        .enumerate()
        .find(|(_, step)| step.id == reference.step_id && !step.completed)
        .ok_or(CoreError::SessionPlanConflict)?;
    if dependencies[index]
        .iter()
        .any(|&ordinal| !plan.steps[ordinal - 1].completed)
    {
        return Err(CoreError::Invalid(
            "Complete the prerequisites before assigning this step.".into(),
        ));
    }
    let mut fields = json!({"step":step.title,"constraints":plan.constraints});
    if let Some(criteria) = step
        .acceptance
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        fields["acceptance"] = Value::String(criteria.into());
    }
    Ok(fields)
}

fn available(conn: &Connection, reference: &CrewPlanStepRef) -> Result<()> {
    // Only the same step conflicts. A sibling step may run on another worker.
    let mut query = conn.prepare_cached(
        "SELECT t.state FROM crew_plan_steps s JOIN crew_tasks t ON t.id = s.task_id
         WHERE s.source_thread_id = ?1 AND s.plan_id = ?2 AND s.step_id = ?3",
    )?;
    let states = query.query_map(
        params![
            reference.source_thread_id,
            reference.plan_id,
            reference.step_id
        ],
        |r| r.get::<_, String>(0),
    )?;
    for state in states {
        if !crate::util::primitives::crew_lifecycle::is_final(&state?) {
            return Err(CoreError::CrewTaskBusy(
                "This plan step already has a Crew task. Stop it before reassigning.".into(),
            ));
        }
    }
    Ok(())
}

pub(super) fn bind(
    tx: &Transaction<'_>,
    task: &CrewTask,
    reference: &CrewPlanStepRef,
) -> Result<()> {
    let project: String = tx
        .query_row(
            "SELECT p.id FROM projects p JOIN threads t ON t.project_id = p.id
         WHERE t.id = ?1 AND p.trusted AND p.removed_at IS NULL",
            [&task.crew_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(CoreError::FolderUntrusted)?;
    selected(tx, &project, reference)?;
    available(tx, reference)?;
    tx.execute(
        "INSERT INTO crew_plan_steps(task_id, source_thread_id, project_id, plan_id, revision, step_id)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        params![task.id, reference.source_thread_id, project, reference.plan_id, reference.revision, reference.step_id],
    )?;
    insert_audit(
        tx,
        &AuditRecord {
            actor: "user".into(),
            action: "crew.plan_step.assigned".into(),
            target: task.id.clone(),
            decision: None,
            source: "user".into(),
            thread_id: Some(task.crew_id.clone()),
            run_id: None,
            detail: json!({"source_thread_id":reference.source_thread_id,"plan_id":reference.plan_id,"revision":reference.revision}),
        },
    )?;
    Ok(())
}

pub(super) fn bound(conn: &Connection, task: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM crew_plan_steps WHERE task_id = ?1)",
        [task],
        |row| row.get(0),
    )?)
}

fn reauthorization_required() -> CoreError {
    CoreError::CrewTaskBusy(
        "This task is bound to a plan step. Stop the task, then explicitly assign the current step again.".into(),
    )
}

impl Store {
    /// Reconcile from the source, including prior revisions and detached plans.
    /// Read scope, ownership, receipts and task state in a single snapshot. The
    /// retained task binding remains useful if a worker thread has been removed.
    pub fn session_plan_assignments(&self, source: &str) -> Result<Vec<SessionPlanAssignment>> {
        let reader = self.reader();
        let tx = reader.unchecked_transaction()?;
        let (project, trusted): (String, bool) = tx
            .query_row(
                "SELECT p.id, p.trusted FROM threads t JOIN projects p ON p.id = t.project_id
             WHERE t.id = ?1 AND p.removed_at IS NULL AND t.removed_project_name IS NULL",
                [source],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("thread".into()))?;
        if !trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let mut stmt = tx.prepare_cached(
            "SELECT s.task_id, s.plan_id, s.revision, s.step_id, t.state,
                    s.revision <> (SELECT MAX(revision) FROM session_plan_revisions WHERE thread_id = ?1),
                    s.claimed_at, s.started_at,
                    (SELECT a.ts FROM audit_events a WHERE a.thread_id = s.worker_thread_id
                     AND a.run_id = s.claimed_run_id AND a.target = s.task_id
                     AND a.action = 'crew.plan_step.accepted' AND a.actor = 'worker'
                     AND a.source = 'crew_accept_step' AND s.started_at IS NOT NULL
                     ORDER BY a.id LIMIT 1)
             FROM crew_plan_steps s
             JOIN crew_tasks t ON t.id = s.task_id
             JOIN session_plan_revisions r ON r.thread_id = s.source_thread_id AND r.revision = s.revision
                 AND r.project_id = s.project_id AND r.plan_id = s.plan_id
             WHERE s.source_thread_id = ?1 AND s.project_id = ?2
               AND EXISTS (SELECT 1 FROM json_each(r.payload, '$.steps') step
                           WHERE json_extract(step.value, '$.id') = s.step_id)
             ORDER BY t.created_at DESC, t.rowid DESC",
        )?;
        let rows = stmt.query_map(params![source, project], |row| {
            let task_state: String = row.get(4)?;
            Ok(SessionPlanAssignment {
                task_id: row.get(0)?,
                plan_id: row.get(1)?,
                revision: row.get(2)?,
                step_id: row.get(3)?,
                active: !crate::util::primitives::crew_lifecycle::is_final(&task_state),
                task_state,
                stale: row.get(5)?,
                claimed_at: row.get(6)?,
                started_at: row.get(7)?,
                accepted_at: row.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// An engine reassignment queues an ordinary brief, which cannot carry
    /// the person's authorization to use the selected plan revision.
    pub(crate) fn require_unbound_crew_retry(&self, task: &str) -> Result<()> {
        if bound(&self.reader(), task)? {
            return Err(reauthorization_required());
        }
        Ok(())
    }

    /// Session recovery can replay the original prompt without its dispatch-only
    /// constraints. Stop before resetting the engine or creating a handoff.
    pub(crate) fn require_unclaimed_crew_run(&self, run: &str) -> Result<()> {
        let claimed: bool = self.reader().query_row(
            "SELECT EXISTS(SELECT 1 FROM crew_plan_steps WHERE claimed_run_id = ?1)",
            [run],
            |row| row.get(0),
        )?;
        if claimed {
            return Err(reauthorization_required());
        }
        Ok(())
    }

    pub(crate) fn preview_crew_plan_step(
        &self,
        project: &str,
        reference: &CrewPlanStepRef,
    ) -> Result<Value> {
        let conn = self.reader();
        let value = selected(&conn, project, reference)?;
        available(&conn, reference)?;
        Ok(value)
    }

    /// A person authorizes exactly one worker run. Neither an interrupted
    /// dispatch nor a successful engine start authorizes another turn.
    pub(crate) fn claim_crew_plan_step(
        &self,
        task: &str,
        worker: &str,
        run: &str,
    ) -> Result<Option<Value>> {
        self.commit(|tx, _| {
            let binding = tx.query_row(
                "SELECT source_thread_id, plan_id, revision, step_id, project_id, claimed_run_id
                 FROM crew_plan_steps WHERE task_id = ?1", [task],
                |row| Ok((CrewPlanStepRef {
                    source_thread_id: row.get(0)?, plan_id: row.get(1)?, revision: row.get(2)?, step_id: row.get(3)?,
                }, row.get::<_, String>(4)?, row.get::<_, Option<String>>(5)?)),
            ).optional()?;
            let Some((reference, project, claimed)) = binding else { return Ok(None) };
            if claimed.is_some() {
                return Err(reauthorization_required());
            }
            if guard_active(tx, &self.epoch, run)?.thread_id != worker {
                return Err(CoreError::SessionPlanConflict);
            }
            let state: Option<String> = tx.query_row(
                "SELECT t.state FROM crew_tasks t JOIN crew_runs r ON r.task_id = t.id
                 JOIN threads w ON w.id = r.worker_thread_id JOIN threads l ON l.id = r.lead_thread_id
                 JOIN projects p ON p.id = l.project_id
                 WHERE t.id = ?1 AND w.id = ?2 AND w.project_id = ?3 AND p.id = ?3
                   AND r.lead_thread_id = t.crew_id AND p.trusted AND p.removed_at IS NULL
                   AND NOT EXISTS(SELECT 1 FROM audit_events WHERE action = 'crew.task.cancel' AND target = ?1)",
                params![task,worker,project], |row| row.get(0),
            ).optional()?;
            if state.as_deref().is_none_or(crate::util::primitives::crew_lifecycle::is_final) {
                return Err(CoreError::TaskEnded);
            }
            let value = selected(tx, &project, &reference)?;
            tx.execute(
                "UPDATE crew_plan_steps SET claimed_run_id = ?2, worker_thread_id = ?3, claimed_at = ?4
                 WHERE task_id = ?1 AND claimed_at IS NULL", params![task,run,worker,now()],
            )?;
            Ok(Some(value))
        })
    }
}

/// Engine start is a delivery receipt, never an assertion of acceptance or completion.
pub(in crate::store) fn record_started(
    tx: &Transaction<'_>,
    worker: &str,
    run: &str,
) -> Result<()> {
    tx.execute(
        "UPDATE crew_plan_steps SET started_at = ?3 WHERE claimed_run_id = ?1
         AND worker_thread_id = ?2 AND started_at IS NULL",
        params![run, worker, now()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::{Fixture, admit, fixture, thread_in};
    use orbyn_contracts::{SessionPlan, SessionPlanStep, UpdateSessionPlan};

    include!("acceptance_tests.rs");

    const TASK: &str = "sha256:plan-task";

    fn assigned() -> (Fixture, String, String, CrewPlanStepRef) {
        let f = fixture();
        let store = &f.store;
        let project = store.thread(&f.thread).unwrap().project_id;
        let worker = thread_in(store, &project);
        let lead = thread_in(store, &project);
        let state = store
            .update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision: 0,
                    plan: Some(SessionPlan {
                        id: String::new(),
                        title: "Private title".into(),
                        markdown: "Private document".into(),
                        constraints: "Read only".into(),
                        steps: ["first", "second"]
                            .map(|id| SessionPlanStep {
                                acceptance: None,
                                evidence: None,
                                depends_on: None,
                                id: id.into(),
                                title: format!("Check {id}"),
                                completed: false,
                            })
                            .to_vec(),
                    }),
                },
            )
            .unwrap();
        let reference = CrewPlanStepRef {
            source_thread_id: f.thread.clone(),
            plan_id: state.plan.unwrap().id,
            revision: 1,
            step_id: "first".into(),
        };
        store
            .writer()
            .execute(
                "INSERT INTO crew_tasks(id,crew_id,run_id,state,created_at,updated_at)
            VALUES(?1,?2,'crew-run','running',?3,?3)",
                params![TASK, lead, now()],
            )
            .unwrap();
        let task = store.crew_task(TASK).unwrap().unwrap();
        store.commit(|tx, _| bind(tx, &task, &reference)).unwrap();
        store.add_crew_run(TASK, &lead, "worker").unwrap();
        store.set_crew_worker(TASK, &worker, "/repo", None).unwrap();
        let run = admit(store, &worker).unwrap().id;
        store.mark_starting(&run).unwrap();
        (f, worker, run, reference)
    }

    #[test]
    fn session_plan_assignments_reconcile_receipts_history_and_finality_after_restart() {
        let (f, worker, run, reference) = assigned();
        let store = &f.store;
        let read = || store.session_plan_assignments(&f.thread).unwrap().remove(0);
        let first = read();
        assert_eq!(
            serde_json::to_value(&first).unwrap(),
            json!({
                "task_id": TASK, "plan_id": reference.plan_id, "revision": 1,
                "step_id": "first", "task_state": "running", "active": true,
                "stale": false, "claimed_at": null, "started_at": null, "accepted_at": null
            })
        );
        assert!(store.session_plan_assignments(&worker).unwrap().is_empty());
        store.claim_crew_plan_step(TASK, &worker, &run).unwrap();
        let claimed = read();
        assert!(claimed.claimed_at.is_some());
        assert!(claimed.started_at.is_none());
        store.mark_running(&run).unwrap();
        let started = read();
        assert_eq!(started.claimed_at, claimed.claimed_at);
        assert!(started.started_at.is_some());
        let mut plan = store.session_plan(&f.thread).unwrap().plan.unwrap();
        plan.steps.reverse();
        store
            .update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision: 1,
                    plan: Some(plan),
                },
            )
            .unwrap();
        let revised = read();
        assert!(revised.stale && revised.active);
        assert_eq!(revised.step_id, "first");
        assert_eq!(revised.revision, 1);
        store
            .update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision: 2,
                    plan: None,
                },
            )
            .unwrap();
        store.move_crew_task(TASK, "needs_person", None).unwrap();
        let held = read();
        assert!(held.stale && held.active);
        store.move_crew_task(TASK, "cancelled", None).unwrap();
        let ended = read();
        assert!(ended.stale && !ended.active);
        assert_eq!(ended.task_state, "cancelled");
        assert_eq!(ended.started_at, started.started_at);
        drop(f.store);
        let reopened = Store::open(&f.path, "epoch-b").unwrap();
        assert_eq!(
            reopened.session_plan_assignments(&f.thread).unwrap(),
            [ended]
        );
    }

    #[test]
    fn session_plan_assignments_check_scope_trust_and_original_step() {
        let (f, _, _, _) = assigned();
        let store = &f.store;
        let source = &f.thread;
        let original = store
            .project(&store.thread(source).unwrap().project_id)
            .unwrap();
        let other = store
            .add_project(crate::store::NewProject {
                path: "/other",
                name: "other",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        store.move_thread(source, &other).unwrap();
        assert!(matches!(
            store.session_plan_assignments(source),
            Err(CoreError::FolderUntrusted)
        ));
        store.trust_project(&other.id, "tester").unwrap();
        assert!(store.session_plan_assignments(source).unwrap().is_empty());
        store.move_thread(source, &original).unwrap();
        assert!(store.session_plan_assignments(source).unwrap()[0].stale);
        store
            .writer()
            .execute(
                "UPDATE crew_plan_steps SET step_id = 'missing' WHERE task_id = ?1",
                [TASK],
            )
            .unwrap();
        assert!(store.session_plan_assignments(source).unwrap().is_empty());
        store
            .writer()
            .execute(
                "UPDATE projects SET removed_at = ?1 WHERE id = ?2",
                params![now(), original.id],
            )
            .unwrap();
        assert!(matches!(
            store.session_plan_assignments(source),
            Err(CoreError::NotFound(_))
        ));
    }

    #[test]
    fn session_plan_dispatch_is_one_shot_and_receipt_requires_scoped_engine_start() {
        let (f, worker, run, mut reference) = assigned();
        let store = &f.store;
        let project = store.thread(&worker).unwrap().project_id;
        assert!(matches!(
            store.preview_crew_plan_step(&project, &reference),
            Err(CoreError::CrewTaskBusy(_))
        ));
        reference.step_id = "second".into();
        assert!(store.preview_crew_plan_step(&project, &reference).is_ok());
        assert!(store.claim_crew_plan_step(TASK, &f.thread, &run).is_err());
        let data = store
            .claim_crew_plan_step(TASK, &worker, &run)
            .unwrap()
            .unwrap();
        assert_eq!(
            data,
            json!({"step":"Check first","constraints":"Read only"})
        );
        assert!(store.claim_crew_plan_step(TASK, &worker, &run).is_err());
        let started = || {
            store
                .reader()
                .query_row(
                    "SELECT started_at IS NOT NULL FROM crew_plan_steps WHERE task_id = ?1",
                    [TASK],
                    |row| row.get::<_, bool>(0),
                )
                .unwrap()
        };
        assert!(!started());
        assert!(matches!(
            store.require_unclaimed_crew_run(&run),
            Err(CoreError::CrewTaskBusy(_))
        ));
        store.mark_running(&run).unwrap();
        assert!(started());
        assert!(matches!(
            store.require_unclaimed_crew_run(&run),
            Err(CoreError::CrewTaskBusy(_))
        ));
        assert!(matches!(
            store.claim_crew_plan_step(TASK, &worker, &run),
            Err(CoreError::CrewTaskBusy(reason)) if reason.contains("explicitly assign")
        ));
        store
            .finish_run(&run, orbyn_contracts::RunState::Completed, None)
            .unwrap();
        let next = admit(store, &worker).unwrap().id;
        store.mark_starting(&next).unwrap();
        store.require_unclaimed_crew_run(&next).unwrap();
        assert!(matches!(
            store.claim_crew_plan_step(TASK, &worker, &next),
            Err(CoreError::CrewTaskBusy(reason)) if reason.contains("explicitly assign")
        ));
        assert_eq!(store.session_plan(&f.thread).unwrap().revision, 1);
    }

    #[test]
    fn session_plan_restart_never_resumes_an_interrupted_assignment() {
        for stage in ["before_claim", "claimed", "started"] {
            let (f, worker, run, _) = assigned();
            let store = &f.store;
            if stage != "before_claim" {
                store.claim_crew_plan_step(TASK, &worker, &run).unwrap();
            }
            if stage == "started" {
                store.mark_running(&run).unwrap();
            }
            assert!(matches!(
                store.resume_crew_task(TASK).unwrap(),
                crate::store::ResumeOutcome::Refused("plan_step")
            ));
            let task_run = store.crew_run(TASK).unwrap().unwrap();
            assert_eq!(task_run.resume_count, 0);
            assert_eq!(task_run.attempts, 0);
            assert!(store.list_queue(&worker).unwrap().is_empty());
        }
    }

    #[test]
    fn session_plan_change_detach_removal_and_cancel_prevent_dispatch() {
        for change in ["revise", "detach", "delete", "cancel"] {
            let (f, worker, run, _) = assigned();
            let store = &f.store;
            match change {
                "delete" => {
                    store
                        .writer()
                        .execute("DELETE FROM threads WHERE id = ?1", [&f.thread])
                        .unwrap();
                }
                "cancel" => {
                    store.begin_crew_cancel(TASK, "user", None).unwrap();
                }
                _ => {
                    let plan = if change == "detach" {
                        None
                    } else {
                        store.session_plan(&f.thread).unwrap().plan
                    };
                    store
                        .update_session_plan(
                            &f.thread,
                            &UpdateSessionPlan {
                                expected_revision: 1,
                                plan,
                            },
                        )
                        .unwrap();
                }
            }
            assert!(
                store.claim_crew_plan_step(TASK, &worker, &run).is_err(),
                "{change}"
            );
            let claimed: bool = store
                .reader()
                .query_row(
                    "SELECT claimed_at IS NOT NULL FROM crew_plan_steps WHERE task_id = ?1",
                    [TASK],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(!claimed);
        }
    }
}
