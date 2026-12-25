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
        self.after_thread_update(id, patch, actor, &thread);
        Ok(thread)
    }
}
