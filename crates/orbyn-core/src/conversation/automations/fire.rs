//! Starts a scheduled task's firing thread with the task's engine, saved model and permission mode.

use orbyn_contracts::{CreateThread, ScheduledTask, Thread, UpdateThread};

use crate::app::Core;
use crate::error::{CoreError, Result};

mod checkout;

impl Core {
    pub(super) fn task_thread(&self, id: &str, project: &str) -> Result<Thread> {
        let thread = self.store.thread(id)?;
        if thread.project_id != project {
            return Err(CoreError::NotFound("thread".into()));
        }
        Ok(thread)
    }

    /// Starts a task: in its thread, or in a new thread with its own engine, saved model and permission mode.
    pub(super) async fn fire(
        &self,
        task: &ScheduledTask,
        prompt: &str,
    ) -> Result<(String, String)> {
        if !self.store.project(&task.project_id)?.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let thread = match &task.thread_id {
            Some(thread) => {
                let bound = self.task_thread(thread, &task.project_id)?;
                self.store.check_task_checkout(task, &bound)?;
                self.verify_scheduled_checkout(&bound).await?;
                bound
            }
            None => {
                let created = self
                    .create_job_thread(CreateThread {
                        project_id: Some(task.project_id.clone()),
                        engine: task.engine.clone(),
                        model: task.model.clone(),
                        title: Some(task.name.clone()),
                        worktree: None,
                        skill_profile: None,
                        base_branch: None,
                        effort: None,
                        options: std::collections::BTreeMap::new(),
                        branch_name_seed: None,
                    })
                    .await?;
                if let Some(mode) = task.permission_mode {
                    let patch = UpdateThread {
                        permission_mode: Some(mode),
                        ..UpdateThread::default()
                    };
                    self.update_thread(&created.id, &patch, "system")?;
                }
                created
            }
        };
        let queued = self.runs.enqueue_scheduled(task, &thread, prompt)?;
        Ok((thread.id, queued.id))
    }
}
