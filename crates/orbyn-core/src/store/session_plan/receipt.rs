//! Service-owned receipts carry the identity used to construct one adapter input.
//! They never contain the prompt, document, constraints or step text.
use orbyn_contracts::AgUiEvent;
use rusqlite::params;
use serde_json::json;

use super::Store;
use crate::error::{CoreError, Result};
use crate::store::{insert_event, runs::guard_active};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SoloPlanStamp {
    // A planless first attempt still fences an attachment before recovery.
    pub plan_id: Option<String>,
    pub revision: u32,
    pub constraints_masked: bool,
}

impl SoloPlanStamp {
    pub(crate) fn event(&self, name: &str, retry: bool) -> Option<AgUiEvent> {
        Some(AgUiEvent::Custom {
            name: name.into(),
            value: json!({
                "plan_id": self.plan_id.as_ref()?,
                "revision": self.revision,
                "attempt": if retry { 2 } else { 1 },
                "constraints_masked": self.constraints_masked,
            }),
        })
    }
}

impl Store {
    /// Check the immutable binding under the same write lock as its prepared
    /// receipt. No transaction spans a call into an external driver.
    pub(crate) fn prepare_solo_plan(
        &self,
        run: &str,
        thread: &str,
        project: &str,
        stamp: &SoloPlanStamp,
        retry: bool,
    ) -> Result<()> {
        let Some(event) = stamp.event("session_plan.prepared", retry) else {
            // No receipt or write transaction on ordinary planless turns. The
            // revision still matters: an attach followed by a detach is a change.
            let current: bool = self.reader().query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM threads t
                    LEFT JOIN session_plan_revisions r ON r.thread_id=t.id AND
                        r.revision=(SELECT MAX(revision) FROM session_plan_revisions WHERE thread_id=t.id)
                    WHERE t.id=?1 AND t.project_id=?2 AND COALESCE(r.revision,0)=?3
                      AND r.payload IS NULL AND (r.project_id IS NULL OR r.project_id=t.project_id)
                 )",
                params![thread, project, stamp.revision], |r| r.get(0),
            )?;
            return if current { Ok(()) } else { Err(changed_plan()) };
        };
        self.commit(|tx, appended| {
            let guard = guard_active(tx, &self.epoch, run)?;
            if guard.thread_id != thread {
                return Err(CoreError::RunClosed);
            }
            let current: bool = tx.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM threads t JOIN projects p ON p.id=t.project_id
                    JOIN session_plan_revisions r ON r.thread_id=t.id AND r.project_id=p.id
                    WHERE t.id=?1 AND p.id=?2 AND p.trusted=1 AND p.removed_at IS NULL
                      AND t.removed_project_name IS NULL AND r.plan_id=?3 AND r.revision=?4
                      AND r.payload IS NOT NULL
                      AND r.revision=(SELECT MAX(revision) FROM session_plan_revisions WHERE thread_id=t.id)
                 )",
                params![thread, project, stamp.plan_id, stamp.revision], |r| r.get(0),
            )?;
            if !current {
                return Err(changed_plan());
            }
            insert_event(tx, appended, thread, Some(run), &event)?;
            Ok(())
        })
    }
}

fn changed_plan() -> CoreError {
    CoreError::Invalid(
        "The session plan or project access changed. Review the session before sending again."
            .into(),
    )
}
