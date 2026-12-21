//! A scheduled prompt cannot follow a thread that moved after the firing check.

use orbyn_contracts::{ScheduledTask, Thread};

use super::{
    CoreError, ModelSelection, QueuedMessage, Result, Store, enqueue_in, params, queued_row,
};

fn normalize_checkout_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut trimmed = normalized.as_str();
    while trimmed.len() > 1
        && trimmed.ends_with('/')
        && !(trimmed.len() == 3 && trimmed.as_bytes()[1] == b':')
    {
        trimmed = &trimmed[..trimmed.len() - 1];
    }
    trimmed.to_owned()
}

impl Store {
    #[cfg(any(test, feature = "test-support"))]
    pub fn enqueue_scheduled(&self, bound: &Thread, prompt: &str) -> Result<QueuedMessage> {
        self.enqueue_checked(None, bound, prompt, None)
    }

    pub fn enqueue_task(
        &self,
        task: &ScheduledTask,
        bound: &Thread,
        prompt: &str,
    ) -> Result<QueuedMessage> {
        self.enqueue_checked(Some(task), bound, prompt, None)
    }

    /// Enqueues a scheduled task prompt and atomically persists `prerequisite_state`
    /// inside the same transaction, only when the task's prerequisite and thread binding
    /// still match `task`.
    pub fn enqueue_task_with_prerequisite(
        &self,
        task: &ScheduledTask,
        bound: &Thread,
        prompt: &str,
        prerequisite_state: Option<&str>,
    ) -> Result<QueuedMessage> {
        self.enqueue_checked(Some(task), bound, prompt, prerequisite_state)
    }

    fn enqueue_checked(
        &self,
        task: Option<&ScheduledTask>,
        bound: &Thread,
        prompt: &str,
        prerequisite_state: Option<&str>,
    ) -> Result<QueuedMessage> {
        self.commit(|tx, _| {
            crate::governance::automations::check_task_target(tx, bound)?;
            crate::governance::automations::check_project_trusted(tx, &bound.project_id)?;
            if let Some(task) = task {
                crate::governance::automations::check_task_checkout(tx, task, bound)?;
                if prerequisite_state.is_some() {
                    let current_json: Option<String> =
                        rusqlite::OptionalExtension::optional(tx.query_row(
                            "SELECT task FROM scheduled_tasks WHERE id = ?1",
                            [&task.id],
                            |row| row.get(0),
                        ))?;
                    let Some(current_json) = current_json else {
                        return Err(CoreError::Stale(
                            "The scheduled task was deleted before starting.".into(),
                        ));
                    };
                    let current: ScheduledTask = serde_json::from_str(&current_json)?;
                    if current.prerequisite != task.prerequisite
                        || current.thread_id != task.thread_id
                    {
                        return Err(CoreError::Stale(
                            "The scheduled task changed before starting.".into(),
                        ));
                    }
                }
            }
            let (bound_worktree, bound_cwd): (Option<String>, String) = tx.query_row(
                "SELECT worktree_path, cwd FROM threads WHERE id = ?1",
                [&bound.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let target =
                normalize_checkout_path(bound_worktree.as_deref().unwrap_or(bound_cwd.as_str()));
            let has_worktree = i32::from(bound_worktree.is_some());
            let mut stmt = tx.prepare(&format!(
                "SELECT t.worktree_path, t.cwd FROM threads t
                 WHERE t.id <> ?1
                   AND (?2 = 1 OR t.worktree_path IS NOT NULL)
                   AND t.id IN (
                     SELECT thread_id FROM queued_messages
                     UNION
                     SELECT thread_id FROM runs WHERE state IN {}
                   )",
                crate::ACTIVE_STATES
            ))?;
            let occupied = stmt.query_map(params![bound.id, has_worktree], |row| {
                Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?))
            })?;
            for entry in occupied {
                let (other_worktree, other_cwd) = entry?;
                let matches_worktree = other_worktree
                    .as_deref()
                    .is_some_and(|path| normalize_checkout_path(path) == target);
                let matches_cwd =
                    bound_worktree.is_some() && normalize_checkout_path(&other_cwd) == target;
                if matches_worktree || matches_cwd {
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
            tx.execute(
                "UPDATE queued_messages SET scheduled = 1 WHERE id = ?1",
                [&id],
            )?;
            if let (Some(task), Some(state)) = (task, prerequisite_state) {
                tx.execute(
                    "UPDATE scheduled_tasks SET prerequisite_state = ?2 WHERE id = ?1",
                    params![task.id, state],
                )?;
            }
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
