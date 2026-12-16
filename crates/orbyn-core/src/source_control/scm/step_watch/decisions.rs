//! Link only paths reported by the pinned commit in the trusted checkout.
//! Never infer changes from a branch name, a dirty tree or review prose.
use super::*;
use crate::crew::decisions::resolve_for_task;
use crate::source_control::git::git_hardened_capped;

impl Core {
    pub(super) async fn watch_decisions(&self, card: &StepWatch) -> Vec<String> {
        let Some(head) = card.head.as_deref() else {
            return vec![];
        };
        if card.status != "failing"
            || card.coverage != "current"
            || !matches!(head.len(), 40 | 64)
            || !head.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return vec![];
        }
        let Ok(decisions) = self.store.list_decisions(&card.project_id) else {
            return vec![];
        };
        if decisions.is_empty() {
            return vec![];
        }
        let Ok(thread) = self.scm_thread_in(&card.thread_id, &card.repo_id).await else {
            return vec![];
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
            return vec![];
        };
        let Ok(paths) = std::str::from_utf8(&bytes) else {
            return vec![];
        };
        let paths = paths
            .split_terminator('\0')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if paths.is_empty() || paths.len() > 64 {
            return vec![];
        }
        let mut ids = resolve_for_task(&decisions, "", &paths, Some(head), &mut Default::default())
            .matches
            .into_iter()
            .map(|m| m.decision_id)
            .collect::<Vec<_>>();
        ids.sort();
        ids.dedup();
        ids
    }
}
