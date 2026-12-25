//! Apply a thread patch and synchronize dependent services after it commits.

use orbyn_contracts::{Thread, UpdateThread};

use crate::app::Core;
use crate::error::Result;

impl Core {
    pub fn update_thread(&self, id: &str, patch: &UpdateThread, actor: &str) -> Result<Thread> {
        self.update_thread_if_mode(id, patch, actor, None)
    }

    /// Rejects the whole patch if the mode used to authorize it has changed.
    pub fn update_thread_if_mode(
        &self,
        id: &str,
        patch: &UpdateThread,
        actor: &str,
        expected: Option<orbyn_contracts::PermissionMode>,
    ) -> Result<Thread> {
        let thread = self
            .store
            .update_thread_if_mode(id, patch, actor, expected)?;
        if patch.permission_mode.is_some() {
            self.sync_channel_bot_permission_modes(id, &thread, actor);
        }
        if patch.settled == Some(true) || patch.archived == Some(true) {
            self.terminals.close(id);
            self.previews.close_thread(id);
        }
        if patch.archived == Some(true) {
            self.retire_crew_channel_thread(id, &thread.project_id);
        }
        if patch.settled == Some(true) {
            self.run_hook_scripts(id, |script| script.run_on_settle);
        }
        Ok(thread)
    }
}
