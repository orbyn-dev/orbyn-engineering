//! Link only paths reported by the pinned commit in the trusted checkout.
//! Never infer changes from a branch name, a dirty tree or review prose.
use super::*;
use crate::source_control::git::git_hardened_capped;

pub(super) struct WatchCrew {
    pub(super) decision_ids: Vec<String>,
    pub(super) changed_paths: Vec<String>,
}

impl WatchCrew {
    fn empty() -> Self {
        Self {
            decision_ids: Vec::new(),
            changed_paths: Vec::new(),
        }
    }
}

impl Core {
    pub(super) async fn watch_decisions(&self, card: &StepWatch) -> WatchCrew {
        let Some(head) = card.head.as_deref() else {
            return WatchCrew::empty();
        };
        if card.status != "failing"
            || card.coverage != "current"
            || !matches!(head.len(), 40 | 64)
            || !head.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return WatchCrew::empty();
        }
        let Ok(thread) = self.scm_thread_in(&card.thread_id, &card.repo_id).await else {
            return WatchCrew::empty();
        };
        let Ok(bytes) = git_hardened_capped(
            Path::new(&thread.cwd),
            &[
                "--no-replace-objects",
                "--no-lazy-fetch",
                "diff-tree",
                "-r",
                "--root",
                "--no-commit-id",
                "--name-only",
                "--no-renames",
                "-z",
                head,
                "--",
            ],
            64 * 1024,
        )
        .await
        else {
            return WatchCrew::empty();
        };
        let Ok(paths) = std::str::from_utf8(&bytes) else {
            return WatchCrew::empty();
        };
        let paths = paths
            .split_terminator('\0')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if paths.is_empty() || paths.len() > 64 {
            return WatchCrew::empty();
        }
        let decision_ids = self
            .store
            .list_decisions(&card.project_id)
            .ok()
            .filter(|decisions| !decisions.is_empty())
            .map(|decisions| Self::matched_watch_decisions(&decisions, &paths, head))
            .unwrap_or_default();
        WatchCrew {
            decision_ids,
            changed_paths: paths,
        }
    }
}
