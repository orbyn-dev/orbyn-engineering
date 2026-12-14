//! The formal verification subject is assigned by Core, never by an agent draft or report.

use orbyn_contracts::CrewGoal;
use rusqlite::{Connection, OptionalExtension, params};

use super::Store;
use crate::error::{CoreError, Result};

// Also run under the writer transaction. A passed subject owns its review and holds
// for that revision even after another candidate has been tried.
fn available(conn: &Connection, goal: &str, head: &str) -> Result<()> {
    let blocked: bool = conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM crew_goal_candidates c JOIN crew_tasks t ON t.id=c.task_id
             WHERE c.goal_id=?1 AND (
                 t.state NOT IN ('stopped','cancelled','needs_person','passed')
                 OR (t.state='passed' AND c.head=?2)
             )
         )",
        params![goal, head],
        |row| row.get(0),
    )?;
    if blocked {
        return Err(CoreError::Invalid(
            "Use the existing verification task. This goal is still verifying or this commit already passed.".into(),
        ));
    }
    Ok(())
}

impl Store {
    pub(crate) fn require_new_goal_candidate(&self, goal: &str, head: &str) -> Result<()> {
        available(&self.reader(), goal, head)
    }

    pub(crate) fn bind_crew_goal_subject(
        &self,
        thread: &str,
        task: &str,
        goal: &CrewGoal,
        head: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            available(tx, &goal.id, head)?;
            let changed = tx.execute(
                "INSERT INTO crew_goal_candidates(task_id,goal_id,baseline_head,head)
                 SELECT r.task_id,g.id,?4,?5 FROM crew_runs r
                 JOIN crew_tasks t ON t.id=r.task_id AND t.state='briefed'
                 JOIN crew_goals g ON g.thread_id=r.lead_thread_id
                 WHERE r.lead_thread_id=?1 AND r.task_id=?2 AND g.id=?3
                   AND g.seq=(SELECT MAX(seq) FROM crew_goals WHERE thread_id=?1)
                   AND g.source_run IS NOT NULL AND g.body=?6
                   AND json_extract(g.body,'$.state')='active'
                   AND json_extract(g.body,'$.plan.delivery')='merge'",
                params![
                    thread,
                    task,
                    goal.id,
                    goal.baseline_head,
                    head,
                    serde_json::to_string(goal)?
                ],
            )?;
            if changed != 1 {
                return Err(CoreError::Invalid(
                    "The goal changed or already has a verification task in progress.".into(),
                ));
            }
            Ok(())
        })
    }

    pub(crate) fn crew_goal_subject(&self, task: &str) -> Result<Option<(String, String, String)>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT goal_id,baseline_head,head FROM crew_goal_candidates WHERE task_id=?1",
                [task],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?)
    }

    pub(crate) fn crew_goal_candidate_tasks(&self, goal_id: &str) -> Result<Vec<String>> {
        let conn = self.reader();
        let mut stmt = conn.prepare(
            "SELECT task_id FROM crew_goal_candidates WHERE goal_id=?1 ORDER BY seq DESC",
        )?;
        Ok(stmt
            .query_map([goal_id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn crew_goal_candidate_task(&self, goal_id: &str) -> Result<Option<String>> {
        Ok(self.reader().query_row(
            "SELECT task_id FROM crew_goal_candidates WHERE goal_id=?1 ORDER BY seq DESC LIMIT 1",
            [goal_id],
            |row| row.get(0),
        ).optional()?)
    }
}
