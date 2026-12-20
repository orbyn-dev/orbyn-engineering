//! Validate a managed destination without creating, switching or repairing it.

use std::path::Path;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::canonicalize;

impl Core {
    pub(super) async fn verify_scheduled_checkout(
        &self,
        thread: &orbyn_contracts::Thread,
    ) -> Result<()> {
        let Some(saved) = &thread.worktree else {
            return Ok(());
        };
        let root = Path::new(&saved.path);
        if canonicalize(root).ok().as_deref() != Some(root)
            || !canonicalize(Path::new(&thread.cwd)).is_ok_and(|cwd| cwd.starts_with(root))
        {
            return Err(CoreError::PolicyDenied(
                "The scheduled worktree is missing or its folder changed.".into(),
            ));
        }
        self.verify_linked_checkout(&thread.project_id, root, &saved.branch)
            .await?;
        // A task may queue behind its own run, but another thread can own the same
        // checkout even when opened as a separate project or through a subfolder.
        for run in self.store.active_runs()? {
            if run.thread_id == thread.id {
                continue;
            }
            let other = self.store.thread(&run.thread_id)?;
            let cwd = Path::new(&other.cwd);
            if cwd.starts_with(root) || canonicalize(cwd).is_ok_and(|real| real.starts_with(root)) {
                return Err(CoreError::PolicyDenied(
                    "Another thread is running in the scheduled worktree.".into(),
                ));
            }
        }
        Ok(())
    }
}
