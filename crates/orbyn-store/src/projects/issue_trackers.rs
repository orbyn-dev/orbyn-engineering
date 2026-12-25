//! The issue tracker a project's issues come from (docs/issues.md, "Create, comment, react, templates and project
//! binding"): two names and no secret. A removed project takes its binding with it through the foreign key.

use rusqlite::{OptionalExtension, params};

use crate::Store;
use crate::error::Result;

/// The tracker and scope a project is bound to, as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueTrackerBinding {
    pub tracker: String,
    pub scope: String,
}

impl Store {
    pub fn project_issue_tracker(&self, project_id: &str) -> Result<Option<IssueTrackerBinding>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT tracker, scope FROM project_issue_trackers WHERE project_id = ?1",
                [project_id],
                |row| {
                    Ok(IssueTrackerBinding {
                        tracker: row.get(0)?,
                        scope: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    /// Connector discovery follows the same project order as list_projects.
    pub fn project_issue_trackers(&self) -> Result<Vec<IssueTrackerBinding>> {
        let conn = self.reader();
        let mut stmt = conn.prepare_cached(
            "SELECT t.tracker, t.scope FROM projects p
            JOIN project_issue_trackers t ON t.project_id=p.id
            WHERE p.scratch=0 ORDER BY p.created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(IssueTrackerBinding {
                tracker: row.get(0)?,
                scope: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Stores the binding, replacing a previous one for the project.
    pub fn set_project_issue_tracker(
        &self,
        project_id: &str,
        tracker: &str,
        scope: &str,
        now: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO project_issue_trackers (project_id, tracker, scope, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (project_id) DO UPDATE SET
                    tracker = excluded.tracker,
                    scope = excluded.scope,
                    created_at = excluded.created_at",
                params![project_id, tracker, scope, now],
            )?;
            Ok(())
        })
    }

    /// Removes the binding; a project with none is already unbound.
    pub fn clear_project_issue_tracker(&self, project_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM project_issue_trackers WHERE project_id = ?1",
                [project_id],
            )?;
            Ok(())
        })
    }
}
