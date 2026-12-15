use std::path::{Path, PathBuf};

use crate::app::Core;
use crate::crew::autopilot::blast::{self, Blast, Facts, read_remotes};
use crate::crew::autopilot::hard::{Ctx, Scene};
use crate::crew::autopilot::read_allowed_hosts;
use crate::error::Result;

/// Where a task's worktree is and what the always-denied list needs to know about it, read once per check.
pub(in crate::crew::autopilot) struct Ground {
    worktree: PathBuf,
    hosts: Vec<String>,
    branch: Option<String>,
    default: Option<String>,
    data: PathBuf,
}

impl Ground {
    pub(in crate::crew::autopilot) async fn read(
        core: &Core,
        worktree: &Path,
        base: Option<&str>,
    ) -> Self {
        Self {
            worktree: worktree.to_owned(),
            hosts: read_allowed_hosts(worktree, base).await,
            branch: current_branch(worktree).await,
            default: default_branch(worktree).await,
            data: core.config.data_dir.clone(),
        }
    }

    pub(in crate::crew::autopilot) fn scene<'a>(
        &'a self,
        protected: &'a [orbyn_contracts::CrewPathPattern],
    ) -> Scene<'a> {
        Scene {
            worktree: &self.worktree,
            protected,
            allowed_hosts: &self.hosts,
            data_dir: Some(&self.data),
            branch: self.branch.as_deref(),
            default_branch: self.default.as_deref(),
        }
    }
}

impl Core {
    /// What the blast-radius guard holds in this command, if anything. It reads this device's two lists and, for a push, the
    /// worktree's own remotes. A list that cannot be read is an error, so the action is denied: not knowing is never a reason to allow.
    pub(in crate::crew::autopilot) async fn guard_of(
        &self,
        ctx: &Ctx<'_>,
        worktree: &Path,
    ) -> Result<Option<Blast>> {
        let pushes = ctx
            .commands
            .iter()
            .any(|c| c.program == "git" && c.args.iter().any(|a| a == "push"));
        let remotes = if pushes {
            read_remotes(worktree).await
        } else {
            std::collections::HashMap::new()
        };
        let facts = Facts::new(self.store.crew_guard_targets()?, remotes);
        Ok(blast::blast(ctx, &facts))
    }
}

pub(in crate::crew::autopilot) fn denied_words(
    id: &str,
    rule: &str,
    detail: Option<&str>,
) -> String {
    match detail {
        Some(detail) if !detail.is_empty() => {
            format!("Denied by Autopilot ({id}): {rule}: {detail}. No approval can change this.")
        }
        _ => format!("Denied by Autopilot ({id}): {rule}. No approval can change this."),
    }
}

async fn current_branch(worktree: &Path) -> Option<String> {
    let out = crate::source_control::git::git(worktree, &["symbolic-ref", "--short", "-q", "HEAD"])
        .await
        .ok()?;
    let name = crate::source_control::git::text(&out);
    (!name.is_empty()).then_some(name)
}

/// The repository's default branch as `origin/HEAD` names it, when there is such a remote.
async fn default_branch(worktree: &Path) -> Option<String> {
    let out = crate::source_control::git::git(
        worktree,
        &["symbolic-ref", "--short", "-q", "refs/remotes/origin/HEAD"],
    )
    .await
    .ok()?;
    let name = crate::source_control::git::text(&out);
    name.strip_prefix("origin/").map(str::to_owned)
}
