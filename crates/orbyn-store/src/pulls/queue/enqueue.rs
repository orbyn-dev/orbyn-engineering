//! A scheduled prompt cannot follow a thread that moved after the firing check.

use orbyn_contracts::{ScheduledTask, Thread};

use super::{
    CoreError, ModelSelection, QueuedMessage, Result, Store, enqueue_in, params, queued_row,
};

impl Store {
    #[cfg(any(test, feature = "test-support"))]
    pub fn enqueue_scheduled(&self, bound: &Thread, prompt: &str) -> Result<QueuedMessage> {
        self.enqueue_checked(None, bound, prompt)
    }

    pub fn enqueue_task(
        &self,
        task: &ScheduledTask,
        bound: &Thread,
        prompt: &str,
    ) -> Result<QueuedMessage> {
        self.enqueue_checked(Some(task), bound, prompt)
    }

    fn enqueue_checked(
        &self,
        task: Option<&ScheduledTask>,
        bound: &Thread,
        prompt: &str,
    ) -> Result<QueuedMessage> {
        self.commit(|tx, _| {
            crate::governance::automations::check_task_target(tx, bound)?;
            if let Some(task) = task {
                crate::governance::automations::check_task_checkout(tx, task, bound)?;
            }
            if let Some(tree) = &bound.worktree {
                let busy: bool = tx.query_row(
                    &format!("SELECT EXISTS (
                        SELECT 1 FROM threads t WHERE t.id <> ?1 AND (t.worktree_path = ?2 OR t.cwd = ?2)
                        AND (EXISTS (SELECT 1 FROM queued_messages WHERE thread_id = t.id)
                          OR EXISTS (SELECT 1 FROM runs WHERE thread_id = t.id AND state IN {}))
                    )", crate::ACTIVE_STATES),
                    params![bound.id, tree.path],
                    |row| row.get(0),
                )?;
                if busy {
                    return Err(CoreError::PolicyDenied(
                        "Another thread has work in the scheduled worktree.".into(),
                    ));
                }
            }
            let id = enqueue_in(
                tx,
                &bound.id,
                prompt,
                &[],
                &ModelSelection::default(),
                false,
                false,
            )?;
            tx.execute("UPDATE queued_messages SET scheduled = 1 WHERE id = ?1", [&id])?;
            Ok(tx.query_row(
                "SELECT * FROM queued_messages WHERE id = ?1",
                [id],
                queued_row,
            )?)
        })
    }
}

/// A prompt may drain before its task history links the queue id. Record the
/// destination on the run when it takes that id, under the admission writer.
pub(super) const LINK_RUN: &str = "
    UPDATE runs SET queued_message_id = ?2, crew_note = ?3,
        queued_destination = (
            SELECT json_object('project_id', t.project_id, 'cwd', t.cwd,
                'branch', CASE WHEN t.worktree_path IS NOT NULL THEN t.worktree_branch END)
            FROM queued_messages q JOIN threads t ON t.id = q.thread_id
            WHERE q.id = ?2 AND q.scheduled = 1 AND t.id = runs.thread_id
        )
    WHERE id = ?1";
