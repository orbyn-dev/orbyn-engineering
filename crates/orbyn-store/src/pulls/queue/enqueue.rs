//! A scheduled prompt cannot follow a thread that moved after the firing check.

use super::{
    CoreError, ModelSelection, QueuedMessage, Result, Store, enqueue_in, params, queued_row,
};

impl Store {
    pub fn enqueue_scheduled(
        &self,
        bound: &orbyn_contracts::Thread,
        prompt: &str,
    ) -> Result<QueuedMessage> {
        self.commit(|tx, _| {
            crate::governance::automations::check_task_target(tx, bound)?;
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
            Ok(tx.query_row(
                "SELECT * FROM queued_messages WHERE id = ?1",
                [id],
                queued_row,
            )?)
        })
    }
}
