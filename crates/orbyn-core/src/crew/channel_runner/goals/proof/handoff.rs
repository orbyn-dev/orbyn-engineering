//! Codex workspace-write cannot lock a linked checkout's Git index. Keep that
//! restriction. Only the service can turn a completed, scoped edit into a local tip.

use std::collections::BTreeSet;
use std::path::Path;

use orbyn_contracts::{
    ActionKind, BotSessionState, CrewBotRole, DelegatedTaskState, DelegationOrigin,
};

use super::{
    ActiveChannelBotRun, Core, CoreError, GoalProof, Result, dedicated_writer, git_hardened,
    git_hardened_capped, require_visible_index, same_repository, text,
};
use crate::crew::{autopilot, bot_drain::BotDrainScheduler};

#[cfg(test)]
mod tests;

pub(super) fn eligible(active: &ActiveChannelBotRun, cwd: &str) -> bool {
    active.role == CrewBotRole::Builder
        && active.depth == 0
        && active.origin == DelegationOrigin::ChiefOfStaff
        && active.worktree_isolated
        && active.worktree.as_deref() == Some(cwd)
        && !BotDrainScheduler::is_unscoped_write_lease(&active.owned_paths)
}

fn refused() -> CoreError {
    CoreError::Invalid("Cannot safely commit the Builder's changes. Inspect the isolated checkout and its assigned paths.".into())
}

pub(super) async fn require_clean_start(root: &Path) -> Result<()> {
    require_visible_index(root).await?;
    if !status(root).await?.is_empty() {
        return Err(refused());
    }
    Ok(())
}

pub(super) async fn commit_if_pending(
    core: &Core,
    active: &ActiveChannelBotRun,
    child: &str,
    proof: &GoalProof,
    base: &str,
    summary: &str,
) -> Result<()> {
    let root = Path::new(&proof.cwd);
    let paths = pending(root).await?;
    if paths.is_empty() {
        // Already committed and no-op workers still use the original receipt path.
        return Ok(());
    }
    if summary
        .lines()
        .filter(|s| s.trim().starts_with("RESULT:"))
        .count()
        != 1
        || active.turn_budget_hit
        || active.waiting_approval
    {
        return Err(refused());
    }
    let lead = core.store.thread(&active.parent_thread_id)?;
    let branch = crate::crew::worktree::bot_worktree_purpose(&lead.id, &active.bot_id)
        .map_err(CoreError::Invalid)?;
    let authorize = || {
        let parent = core.store.thread(&lead.id)?;
        let worker = core.store.thread(child)?;
        let goal = core.store.crew_goal(&lead.id)?.ok_or_else(refused)?;
        let lease = core
            .crew
            .bot_drain
            .snapshot(&lead.id, &active.bot_id)
            .ok_or_else(refused)?;
        if lease.state != BotSessionState::Executing
            || lease.active_task_state != Some(DelegatedTaskState::Running)
            || lease.active_task_id.as_deref() != Some(active.task_id.as_str())
            || !lease.is_writer
            || lease.worktree_path != active.worktree
            || lease.owned_paths != active.owned_paths
            || parent.cwd != lead.cwd
            || parent.project_id != active.project_id
            || worker.cwd != proof.cwd
            || worker.project_id != parent.project_id
            || !core.store.project(&parent.project_id)?.trusted
            || !core.goal_lead_allowed(&parent)
            || goal.state != "active"
            || goal.baseline_head != proof.baseline
            || goal.checks != proof.checks
            || !goal.attempts.iter().any(|a| {
                a.task_id == active.task_id
                    && a.bot_id == active.bot_id
                    && a.state == "running"
                    && a.superseded_at.is_none()
                    && a.provider.as_deref() == Some("codex")
                    && a.evidence.as_deref() == Some(base)
            })
        {
            return Err(refused());
        }
        core.validate_goal_checks(&parent, &goal)
    };
    authorize()?;
    let checkout = Checkout {
        lead: &lead.cwd,
        worker: &proof.cwd,
        branch: &branch,
        base,
        data: &core.config.data_dir,
        checks: &proof.checks,
        owned: &active.owned_paths,
    };
    checkout.commit(paths, authorize).await
}

async fn status(root: &Path) -> Result<Vec<u8>> {
    git_hardened_capped(
        root,
        &[
            "-c",
            "core.untrackedCache=false",
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
        16 * 1024,
    )
    .await
}

async fn pending(root: &Path) -> Result<BTreeSet<String>> {
    let bytes = status(root).await?;
    let mut paths = BTreeSet::new();
    for entry in bytes.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        // No pre-staged files, conflicts, deletions, renames, or type changes.
        let name = entry
            .strip_prefix(b" M ")
            .or_else(|| entry.strip_prefix(b"?? "))
            .ok_or_else(refused)?;
        let name = std::str::from_utf8(name).map_err(|_| refused())?;
        if name.contains(['\\', ':'])
            || name.chars().any(char::is_control)
            || name.split('/').any(|part| {
                let lower = part.to_ascii_lowercase();
                matches!(part, "" | "." | "..")
                    || lower.starts_with(".git")
                    || lower.starts_with(".env")
                    || lower == ".orbyn"
            })
            || !paths.insert(name.to_owned())
            || paths.len() > 128
        {
            return Err(refused());
        }
    }
    Ok(paths)
}

struct Checkout<'a> {
    lead: &'a str,
    worker: &'a str,
    branch: &'a str,
    base: &'a str,
    data: &'a Path,
    checks: &'a [String],
    owned: &'a [String],
}

impl Checkout<'_> {
    async fn validate(&self, paths: &BTreeSet<String>) -> Result<()> {
        let root = Path::new(self.worker);
        same_repository(self.lead, self.worker).await?;
        dedicated_writer(self.lead, self.worker, self.branch, self.base).await?;
        require_visible_index(root).await?;
        if paths.is_empty() || BotDrainScheduler::is_unscoped_write_lease(self.owned) {
            return Err(refused());
        }
        let grants = self
            .owned
            .iter()
            .map(|s| autopilot::validate_channel_owned_path(s).map_err(CoreError::Invalid))
            .collect::<Result<Vec<_>>>()?;
        let scene = autopilot::Scene {
            worktree: root,
            protected: &[],
            allowed_hosts: &[],
            data_dir: Some(self.data),
            branch: Some(self.branch),
            default_branch: None,
        };
        let names = paths.iter().cloned().collect::<Vec<_>>();
        if autopilot::refuse(ActionKind::FileChange, "", &names, &scene).is_some()
            || !autopilot::sensitive(&names, &[], self.checks).is_empty()
        {
            return Err(refused());
        }
        for name in paths {
            if !grants.iter().any(|grant| grant.covers_git_path(name)) {
                return Err(refused());
            }
            let mut file = root.to_path_buf();
            for part in name.split('/') {
                file.push(part);
                let metadata = tokio::fs::symlink_metadata(&file).await?;
                if metadata.is_symlink() || !(metadata.is_dir() || metadata.is_file()) {
                    return Err(refused());
                }
            }
            let metadata = tokio::fs::metadata(&file).await?;
            #[cfg(unix)]
            if std::os::unix::fs::MetadataExt::nlink(&metadata) != 1 {
                return Err(refused());
            }
            if !metadata.is_file() || metadata.len() > 1024 * 1024 {
                return Err(refused());
            }
        }
        Ok(())
    }

    async fn commit(
        &self,
        paths: BTreeSet<String>,
        authorize: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let root = Path::new(self.worker);
        self.validate(&paths).await?;
        if pending(root).await? != paths {
            return Err(refused());
        }
        authorize()?;
        // Never reset the index on error. Preserve any racing edits for inspection.
        let mut args = vec!["--literal-pathspecs", "add", "--"];
        args.extend(paths.iter().map(String::as_str));
        git_hardened(root, &args).await?;
        let tree = text(&git_hardened(root, &["write-tree"]).await?);
        verify_tree(root, self.base, &tree, paths).await?;
        let tip = text(
            &git_hardened(
                root,
                &[
                    "-c",
                    "user.name=Orbyn",
                    "-c",
                    "user.email=orbyn@localhost",
                    "-c",
                    "commit.gpgSign=false",
                    "commit-tree",
                    &tree,
                    "-p",
                    self.base,
                    "-m",
                    "Apply scoped Crew Builder changes",
                ],
            )
            .await?,
        );
        dedicated_writer(self.lead, self.worker, self.branch, self.base).await?;
        require_visible_index(root).await?;
        // A concurrent edit, new untracked file, or unresolved path invalidates
        // the handoff even if the staged tree itself still matches.
        if status(root)
            .await?
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .any(|s| !s.starts_with(b"A  ") && !s.starts_with(b"M  "))
        {
            return Err(refused());
        }
        let branch = format!("refs/heads/{}", self.branch);
        if text(&git_hardened(root, &["symbolic-ref", "HEAD"]).await?) != branch
            || text(&git_hardened(root, &["write-tree"]).await?) != tree
        {
            return Err(refused());
        }
        authorize()?;
        git_hardened(
            root,
            &["update-ref", "--no-deref", &branch, &tip, self.base],
        )
        .await?;
        Ok(())
    }
}

/// Inspect the immutable tree, including both sides of every rename. A change
/// to the index during staging must never widen the service's commit.
async fn verify_tree(
    root: &Path,
    base: &str,
    tree: &str,
    mut paths: BTreeSet<String>,
) -> Result<()> {
    let diff = git_hardened_capped(
        root,
        &[
            "diff",
            "--raw",
            "-z",
            "--no-abbrev",
            "--no-renames",
            "--no-ext-diff",
            "--ignore-submodules=none",
            base,
            tree,
            "--",
        ],
        64 * 1024,
    )
    .await?;
    let mut fields = std::str::from_utf8(&diff)
        .map_err(|_| refused())?
        .split_terminator('\0');
    while let Some(header) = fields.next() {
        let parts = header.split(' ').collect::<Vec<_>>();
        let [
            ":000000" | ":100644" | ":100755",
            "100644" | "100755",
            _,
            blob,
            "A" | "M",
        ] = parts.as_slice()
        else {
            return Err(refused());
        };
        if !paths.remove(fields.next().ok_or_else(refused)?) {
            return Err(refused());
        }
        let content = git_hardened_capped(root, &["cat-file", "blob", blob], 1024 * 1024).await?;
        let content = String::from_utf8(content).map_err(|_| refused())?;
        if content.contains('\0')
            || crate::crew::find_secret(&serde_json::Value::String(content)).is_some()
        {
            return Err(refused());
        }
    }
    if !paths.is_empty() {
        return Err(refused());
    }
    Ok(())
}
