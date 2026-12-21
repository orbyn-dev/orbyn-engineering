//! A branch with no thread (issue 2751, frame `pr-detail-none`): what it changes, the title a pull
//! request from it would carry, and pushing it or opening that pull request. Everything here is read
//! from the branch and its repository, never from a thread or its worktree.

use std::path::Path;

use orbyn_contracts::{BranchAction, BranchChanges, GitActionResult};

use super::{PUSH_TIMEOUT, git_user, phase};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::branch_names;
use crate::source_control::forge::auth_context::with_optional_forge_auth;
use crate::source_control::forge::{create_pull, forge_of};
use crate::source_control::git::{git, text};

/// The branches a pull request usually targets, best first: the remote's own default, then the
/// common names, remote before local.
const BASES: [&str; 4] = ["origin/main", "origin/master", "main", "master"];

async fn resolves(cwd: &Path, name: &str) -> bool {
    git(
        cwd,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{name}^{{commit}}"),
        ],
    )
    .await
    .is_ok()
}

/// The branch this one would merge into, as a ref that exists: `origin`'s default branch, else
/// `main` or `master`. A branch is never its own base, so the default branch itself has none.
async fn base_of(cwd: &Path, branch: &str) -> Option<String> {
    let default = git(
        cwd,
        &["symbolic-ref", "--short", "-q", "refs/remotes/origin/HEAD"],
    )
    .await
    .ok()
    .map(|raw| text(&raw))
    .filter(|name| !name.is_empty());
    let own = format!("origin/{branch}");
    for name in default.iter().map(String::as_str).chain(BASES) {
        if name != branch && name != own && resolves(cwd, name).await {
            return Some(name.to_owned());
        }
    }
    None
}

/// Files and lines the branch's own commits change against its base (`git diff base...tip`).
/// `None` when no base exists or the diff cannot be read: the page then shows no counts.
pub(super) async fn branch_changes(cwd: &Path, branch: &str, tip: &str) -> Option<BranchChanges> {
    let base = base_of(cwd, branch).await?;
    let raw = git(cwd, &["diff", "--numstat", &format!("{base}...{tip}")])
        .await
        .ok()?;
    let (mut files, mut additions, mut deletions) = (0, 0, 0);
    for line in text(&raw).lines() {
        let mut parts = line.split('\t');
        files += 1;
        // A binary file counts as a file and shows `-` for its lines.
        additions += parts
            .next()
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(0);
        deletions += parts
            .next()
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(0);
    }
    Some(BranchChanges {
        base,
        files,
        additions,
        deletions,
    })
}

/// `fix/login-page` as words: `Fix login page`.
fn spelled(branch: &str) -> String {
    let words = branch.replace(['/', '-', '_'], " ");
    let mut chars = words
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect::<Vec<_>>();
    if let Some(first) = chars.first_mut() {
        *first = first.to_ascii_uppercase();
    }
    chars.into_iter().collect()
}

/// The title a pull request from the branch starts with: the subject of its first commit past the
/// base, else the branch name as words.
pub(super) async fn drafted_title(
    cwd: &Path,
    branch: &str,
    changes: Option<&BranchChanges>,
    tip: &str,
) -> String {
    if let Some(changes) = changes
        && let Ok(raw) = git(
            cwd,
            &["log", "--format=%s", &format!("{}..{tip}", changes.base)],
        )
        .await
        && let Some(subject) = text(&raw).lines().rfind(|line| !line.trim().is_empty())
    {
        return subject.trim().to_owned();
    }
    spelled(branch)
}

impl Core {
    /// Pushes the branch to `origin` and/or opens a pull request from it, in that order, stopping at
    /// the first failure. The branch is named in the request, so no thread has to work on it: the push
    /// runs in the project's repository and the forge is asked to open the pull request from the branch.
    pub async fn branch_action(
        &self,
        project_id: &str,
        action: &BranchAction,
        actor: &str,
    ) -> Result<GitActionResult> {
        let branch = action.branch.as_str();
        if !branch_names::is_valid_branch_name(branch) {
            return Err(CoreError::Invalid(
                "That is not a valid branch name.".into(),
            ));
        }
        let (_, path) = self.branch_site(project_id, action.repo_id.as_deref())?;
        let cwd = path.as_path();
        let local = format!("refs/heads/{branch}");
        if !resolves(cwd, &local).await {
            return Err(CoreError::NotFound("branch".into()));
        }
        let mut phases = Vec::new();
        if action.push {
            let auth = self
                .enforce_checkout_forge_write(cwd, Some(project_id))
                .await?;
            self.scm_audit(actor, "git.push", branch, None)?;
            let outcome = with_optional_forge_auth(
                auth,
                git_user(cwd, &["push", "-u", "origin", branch], PUSH_TIMEOUT),
            )
            .await
            .map(|_| None);
            self.scm_reads.project_all_changed(project_id);
            let ok = outcome.is_ok();
            phases.push(phase("push", outcome));
            if !ok {
                return Ok(GitActionResult {
                    phases,
                    notice: None,
                });
            }
        }
        if let Some(draft) = &action.pull_request {
            let auth = self
                .enforce_checkout_forge_write(cwd, Some(project_id))
                .await?;
            self.scm_audit(actor, "git.pull_request", &draft.title, None)?;
            let title = match draft.title.trim() {
                "" => spelled(branch),
                title => title.to_owned(),
            };
            let body = if self.orbyn_coauthor_attribution_enabled(Some(project_id)) {
                crate::source_control::attribution::append_body_attribution(&draft.body)
            } else {
                draft.body.clone()
            };
            let outcome = async {
                let forge = forge_of(cwd).await?;
                self.ensure_host_enabled(forge)?;
                with_optional_forge_auth(
                    auth,
                    create_pull(forge, cwd, branch, &title, &body, draft.base.as_deref()),
                )
                .await
            }
            .await
            .map(Some);
            self.scm_reads.lists_changed();
            phases.push(phase("pull_request", outcome));
        }
        Ok(GitActionResult {
            phases,
            notice: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::spelled;

    #[test]
    fn a_branch_name_is_spelled_as_words() {
        assert_eq!(spelled("fix/login-page"), "Fix login page");
        assert_eq!(spelled("feat_x"), "Feat x");
        assert_eq!(spelled("main"), "Main");
    }
}
