//! Shared Team turn-context helpers.
use std::path::Path;

use orbyn_contracts::Thread;

use crate::app::Core;
use crate::crew::skills::RepoStackProfile;

impl Core {
    pub(crate) async fn crew_ctx(
        core: Option<&Self>,
        thread: &Thread,
        prompt: &str,
        selected: &[String],
    ) -> Option<String> {
        match core {
            Some(core) => {
                core.crew_turn_context_with_sem(thread, prompt, selected)
                    .await
            }
            None => None,
        }
    }
}

/// Runs cached manifest detection without blocking an async worker thread.
pub(super) async fn detect_stack(cwd: &str) -> Option<RepoStackProfile> {
    let cwd = cwd.to_owned();
    tokio::task::spawn_blocking(move || RepoStackProfile::detect_cached(Path::new(&cwd)))
        .await
        .ok()
}
