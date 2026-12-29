//! A plan handoff creates its own lead. Only the bound source belongs to the person.
use orbyn_contracts::FlowRunFollowUp;
use rusqlite::OptionalExtension;

use super::{Result, Store};

impl Store {
    /// Resolve in one read. A stale binding must never fall back to a protocol lead.
    pub fn crew_follow_up(&self, task: &str) -> Result<Option<FlowRunFollowUp>> {
        Ok(self.reader().query_row(
            "SELECT t.id, p.id FROM crew_tasks c
             JOIN crew_runs r ON r.task_id=c.id AND r.lead_thread_id=c.crew_id
             JOIN threads l ON l.id=r.lead_thread_id
             JOIN projects p ON p.id=l.project_id AND p.trusted=1 AND p.removed_at IS NULL AND p.scratch=0
             LEFT JOIN crew_plan_steps s ON s.task_id=c.id
             JOIN threads t ON t.id=COALESCE(s.source_thread_id,l.id) AND t.project_id=p.id
             WHERE c.id=?1 AND l.archived_at IS NULL AND l.removed_project_name IS NULL
               AND t.archived_at IS NULL AND t.removed_project_name IS NULL AND t.scratch=0
               AND t.parent_thread_id IS NULL AND t.relation IS NOT 'subagent'
               AND NOT EXISTS(SELECT 1 FROM crew_runs WHERE worker_thread_id=t.id)
               AND NOT EXISTS(SELECT 1 FROM crew_background_runs WHERE id=t.id)
               AND ((s.project_id=p.id AND EXISTS(
                    SELECT 1 FROM session_plan_revisions v WHERE v.thread_id=t.id
                    AND v.project_id=p.id AND v.plan_id=s.plan_id AND v.revision=s.revision))
                 OR (s.task_id IS NULL AND EXISTS(
                    SELECT 1 FROM thread_messages m WHERE m.thread_id=t.id AND m.role='user'
                    AND m.ts<=c.created_at AND LTRIM(m.text, ' ' || char(9) || char(10) || char(13))
                        NOT LIKE '<crew-chief-nudge%')))",
            [task],
            |row| Ok(FlowRunFollowUp {thread_id: row.get(0)?, project_id: row.get(1)?}),
        ).optional()?)
    }
}
