//! Starts a scheduled task's firing thread with the task's engine, saved model and permission mode.

use orbyn_contracts::{CreateThread, ScheduledTask, UpdateThread};

use crate::app::Core;
use crate::error::{CoreError, Result};

impl Core {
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
            Some(thread) => thread.clone(),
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
                created.id
            }
        };
        let queued = self.runs.enqueue(&thread, prompt, &[])?;
        Ok((thread, queued.id))
    }
}
