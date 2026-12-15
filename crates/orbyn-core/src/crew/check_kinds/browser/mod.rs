//! Core integration for the desktop browser host and per-task page evidence directory.

use std::path::PathBuf;
use std::sync::Arc;

pub use orbyn_crew::check_kinds::browser::*;

use crate::app::Core;

impl Core {
    /// The desktop host registers its browser here when it starts. A second call replaces the first.
    pub fn set_browser_host(&self, host: Option<Arc<dyn BrowserHost>>) {
        *self
            .crew
            .browser_host
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = host;
    }

    pub(in crate::crew) fn browser_host(&self) -> Option<Arc<dyn BrowserHost>> {
        self.crew
            .browser_host
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Where a task's page evidence is kept: under the data directory, one folder per task.
    pub(in crate::crew) fn crew_page_evidence_dir(&self, task_id: &str) -> PathBuf {
        self.config
            .data_dir
            .join("crew-evidence")
            .join(evidence_folder_name(task_id))
    }
}
