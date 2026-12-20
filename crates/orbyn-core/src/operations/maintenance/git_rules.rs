use std::path::Path;

use crate::settings::preferences::WorktreeRules;
use crate::source_control::git::{git, text};
use crate::util::unix_now;

use super::DAY;

/// Where a worktree stands, read from Git alone (no network, no forge).
enum TreeState {
    /// Its tip is still the commit it was cut from: it has no work of its own.
    Unchanged,
    /// It has work, and its tip is an ancestor of the branch the project's own folder has checked
    /// out. A squash or rebase merge leaves the tip outside that branch, so it is not this.
    Merged(String),
    Neither,
}

async fn tree_state(path: &str, base: &str, project: &str) -> TreeState {
    // A name that could be read as an option is never passed to Git.
    if base.is_empty() || base.starts_with('-') {
        return TreeState::Neither;
    }
    let tree = Path::new(path);
    let rev = |name: String| async move {
        git(tree, &["rev-parse", "--verify", "--quiet", &name])
            .await
            .map(|out| text(&out).trim().to_owned())
            .ok()
    };
    let (Some(head), Some(cut)) = (
        rev("HEAD^{commit}".into()).await,
        rev(format!("{base}^{{commit}}")).await,
    ) else {
        return TreeState::Neither;
    };
    if head == cut {
        return TreeState::Unchanged;
    }
    // The full ref, never `--short`: a tag named like the branch makes the short form `heads/main`.
    let Ok(head_ref) = git(Path::new(project), &["symbolic-ref", "HEAD"]).await else {
        return TreeState::Neither;
    };
    let head_ref = text(&head_ref).trim().to_owned();
    let Some(branch) = head_ref
        .strip_prefix("refs/heads/")
        .filter(|name| !name.is_empty())
    else {
        return TreeState::Neither;
    };
    match git(tree, &["merge-base", "--is-ancestor", "HEAD", &head_ref]).await {
        Ok(_) => TreeState::Merged(branch.to_owned()),
        Err(_) => TreeState::Neither,
    }
}

/// Whether a reason came from one of the Git-state rules rather than the settled age.
pub(super) fn is_git_rule(reason: &str) -> bool {
    reason.starts_with("Merged into ") || reason == "Unchanged since it was made"
}

/// The reason a Git-state rule lets this worktree go, when one does and its age has passed.
pub(super) async fn git_rule_reason(
    rules: &WorktreeRules,
    path: &str,
    base: &str,
    project: &str,
    settled: i64,
) -> Option<String> {
    let old_enough = |age: Option<i64>| age.is_some_and(|age| unix_now() - settled >= age * DAY);
    match tree_state(path, base, project).await {
        TreeState::Merged(branch) if old_enough(rules.merged) => {
            Some(format!("Merged into {branch}"))
        }
        TreeState::Unchanged if old_enough(rules.unchanged) => {
            Some("Unchanged since it was made".to_owned())
        }
        _ => None,
    }
}
