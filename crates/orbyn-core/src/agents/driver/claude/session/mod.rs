//! Native Claude CLI rewind: the rewind point waits on the driver until the
//! next resume carries it as `--resume-session-at`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use super::ClaudeDriver;
use crate::agents::claude_history;
use crate::error::{CoreError, Result};

/// Rewind points noted by `revert_session` and waiting for the session's next resume.
static PENDING_RESUME: LazyLock<Mutex<HashMap<(String, String), String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

impl ClaudeDriver {
    fn resume_key(&self, session: &str) -> (String, String) {
        (self.instance_id().to_owned(), session.to_owned())
    }

    pub(super) fn peek_resume_at(&self, session: Option<&str>) -> Option<String> {
        let session = session?;
        PENDING_RESUME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&self.resume_key(session))
            .cloned()
    }

    pub(super) fn take_resume_at(&self, session: &str) -> Option<String> {
        PENDING_RESUME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.resume_key(session))
            .filter(|at| claude_history::valid_uuid(at))
    }

    pub(super) fn note_resume_at(&self, session: &str, at: &str) -> Result<()> {
        if !claude_history::valid_uuid(at) {
            return Err(CoreError::Invalid(
                "A Claude rewind needs a message id.".into(),
            ));
        }
        PENDING_RESUME
            .lock()
            .map_err(|_| CoreError::Internal("The rewind point store is unavailable.".into()))?
            .insert(self.resume_key(session), at.to_owned());
        Ok(())
    }

    pub(super) fn clear_resume_at(&self) {
        let instance = self.instance_id().to_owned();
        PENDING_RESUME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(point_instance, _), _| *point_instance != instance);
    }

    pub(super) fn clear_resume_at_except(&self, session: &str) {
        let instance = self.instance_id().to_owned();
        PENDING_RESUME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(point_instance, point_session), _| {
                *point_instance != instance || point_session == session
            });
    }

    pub(super) fn forget_resume_at(&self, session: &str) {
        PENDING_RESUME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.resume_key(session));
    }

    fn projects_root(&self) -> Option<PathBuf> {
        super::account::env::resolve_config_dir(self.config_dir.as_deref())
            .map(|dir| dir.join("projects"))
    }

    pub(super) fn revert_cli(
        &self,
        cwd: &Path,
        session: &str,
        before_turn: &str,
    ) -> Result<Option<String>> {
        let configured_projects = self.projects_root();
        let at = match configured_projects.as_deref() {
            Some(root) => claude_history::resume_point_in(root, session, before_turn, Some(cwd))?,
            None => claude_history::resume_point(session, before_turn, Some(cwd))?,
        };
        self.note_resume_at(session, &at)?;
        let rollback_root = configured_projects
            .or_else(|| crate::agents::usage::history_root(crate::agents::usage::Engine::Claude));
        if let Some(root) = rollback_root {
            let _ = super::parity::memory_rollback::rollback_auto_memory(
                &root,
                session,
                Some(cwd),
                &at,
            );
        }
        Ok(None)
    }
}
