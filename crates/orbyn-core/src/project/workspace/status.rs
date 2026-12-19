use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{StreamExt, stream};
use orbyn_contracts::{
    IncomingCommit, LibraryStatus, TargetStatus, TargetWorktree, WorkspaceStatus,
};
use serde_json::Value;

use super::boundary::{check_target, dirty_files, head, native_skills_available, validate_library};
use super::{HOSTS, INSTRUCTIONS, Workspace, WorkspaceState};
use crate::error::Result;
use crate::source_control::git::{git, is_git_repo, linked_worktrees, text};

/// How long a computed status answers repeat requests before it is read again in the
/// background. Every Git call behind it is local, but a registered checkout with many
/// worktrees costs seconds to read, so a request never waits for that read when an
/// earlier answer exists.
pub(super) const STATUS_FRESH: Duration = Duration::from_secs(15);
/// Past this, an earlier status is no longer shown without waiting for a new one. A window
/// reads again on `data_changed`, but it may have missed one, so this stays short.
pub(super) const STATUS_MAX_AGE: Duration = Duration::from_secs(60);
/// Checkouts and worktrees read at the same time.
pub(super) const STATUS_PARALLEL: usize = 6;
/// Git processes a status read has running at once, across all its checkouts and
/// worktrees: each holds a few file descriptors, and a desktop app's soft limit is low.
pub(super) const STATUS_GIT_PROCESSES: usize = 6;

pub(super) fn status_git() -> &'static tokio::sync::Semaphore {
    static GATE: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    GATE.get_or_init(|| tokio::sync::Semaphore::new(STATUS_GIT_PROCESSES))
}

/// Runs one Git read of a status once a slot is free. Git itself is started with
/// `GIT_OPTIONAL_LOCKS=0`, so a background read never takes the index lock an agent's
/// commit needs.
pub(super) async fn gated<T>(read: impl std::future::Future<Output = T>) -> T {
    let _slot = status_git().acquire().await;
    read.await
}

pub(super) async fn branch_of(root: &Path) -> Option<String> {
    let name = git(root, &["symbolic-ref", "--short", "-q", "HEAD"])
        .await
        .ok()?;
    Some(text(&name))
}

pub(super) async fn upstream_of(root: &Path) -> Option<String> {
    let name = git(root, &["rev-parse", "--abbrev-ref", "@{upstream}"])
        .await
        .ok()?;
    Some(text(&name))
}

pub(super) async fn ahead_behind(root: &Path) -> Result<(u32, u32)> {
    let counts = git(
        root,
        &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
    )
    .await?;
    let counts = text(&counts);
    let mut parts = counts.split_whitespace().map(|n| n.parse().unwrap_or(0));
    Ok((parts.next().unwrap_or(0), parts.next().unwrap_or(0)))
}

pub(super) async fn incoming(root: &Path) -> Result<Vec<IncomingCommit>> {
    let log = git(root, &["log", "--format=%H%x09%s", "HEAD..@{upstream}"]).await?;
    Ok(String::from_utf8_lossy(&log)
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(sha, subject)| IncomingCommit {
            sha: sha.to_owned(),
            subject: subject.to_owned(),
        })
        .collect())
}

impl Workspace {
    /// The last status answers at once; one read in the background brings it up to
    /// date, and `workspace` is announced when it changed. With none kept for these
    /// projects, the call waits for the read.
    pub async fn status(
        self: &Arc<Self>,
        projects: &[orbyn_contracts::Project],
    ) -> Result<WorkspaceStatus> {
        let covered: Vec<String> = projects
            .iter()
            .map(|project| format!("{}={}", project.id, project.path))
            .collect();
        let key = crate::util::swr::key(&[&covered.join(",")]);
        let (workspace, projects) = (self.clone(), projects.to_vec());
        self.status_reads
            .get(&key, "workspace", false, move || async move {
                workspace.compute_status(&projects).await
            })
            .await
    }

    pub(super) async fn compute_status(
        &self,
        projects: &[orbyn_contracts::Project],
    ) -> Result<WorkspaceStatus> {
        let _reader = self.library_access.read().await;
        let Some(state) = self.current() else {
            return Ok(WorkspaceStatus {
                configured: false,
                default_url: self.default_url.clone(),
                library: None,
                targets: Vec::new(),
            });
        };
        if !state.adopted
            && let Err(error) = self.repair_managed_skill_links(&state).await
        {
            tracing::warn!(
                root = %state.root.display(),
                error = %error,
                "could not repair missing skill symlinks while computing workspace status"
            );
        }
        let root = &state.root;
        // Futures are built up front: a closure over the borrowed project would
        // not satisfy the handler's `Send` bound.
        let checkouts: Vec<_> = projects
            .iter()
            .filter(|project| Path::new(&project.path) != root)
            .map(|project| target_status(root, project))
            .collect();
        let (library, targets) = tokio::join!(
            library_status(&state, self.snapshot_error()),
            stream::iter(checkouts)
                .buffered(STATUS_PARALLEL)
                .collect::<Vec<_>>()
        );
        Ok(WorkspaceStatus {
            configured: true,
            default_url: self.default_url.clone(),
            library: Some(library),
            targets,
        })
    }
}

/// What the library is, in the upstream's terms: a snapshot's own commit is local.
pub(super) async fn revision_of(state: &WorkspaceState) -> Result<String> {
    match &state.snapshot {
        Some(revision) => Ok(revision.clone()),
        None => head(&state.root).await,
    }
}

pub(super) fn fallback_problem_message() -> String {
    if cfg!(windows) {
        "Skill links did not materialize, so engines use the MCP skill route. On Windows, \
         enable Developer Mode and set core.symlinks to true, then clone again."
            .to_owned()
    } else {
        "Skill links did not materialize, so engines use the MCP skill route.".to_owned()
    }
}

pub(super) async fn library_status(
    state: &WorkspaceState,
    snapshot_error: Option<String>,
) -> LibraryStatus {
    let root = &state.root;
    let plain_snapshot = state.snapshot.is_some() && !root.join(".git").exists();
    let validate = async {
        if plain_snapshot {
            None
        } else {
            gated(validate_library(root))
                .await
                .err()
                .map(|e| e.to_string())
        }
    };
    let position = async {
        let upstream = gated(upstream_of(root)).await;
        let counts = if upstream.is_some() {
            gated(ahead_behind(root)).await.unwrap_or((0, 0))
        } else {
            (0, 0)
        };
        (upstream, counts)
    };
    let (problem, dirty, (upstream, (ahead, behind)), revision, branch) = tokio::join!(
        validate,
        async { gated(dirty_files(root)).await.unwrap_or_default() },
        position,
        gated(revision_of(state)),
        gated(branch_of(root))
    );
    let native_skills = native_skills_available(root);
    let problem = problem.or_else(|| (!native_skills).then(fallback_problem_message));
    LibraryStatus {
        path: root.to_string_lossy().into_owned(),
        adopted: state.adopted,
        snapshot: state.snapshot.is_some(),
        snapshot_error: state.snapshot.is_some().then_some(snapshot_error).flatten(),
        revision: revision.unwrap_or_default(),
        branch,
        dirty: !dirty.is_empty(),
        dirty_files: dirty,
        upstream,
        ahead,
        behind,
        previous_revision: state
            .rollback
            .as_ref()
            .map(|rollback| rollback.from.clone()),
        native_skills,
        problem,
    }
}

pub(super) fn same_name_skills(root: &Path, target: &Path) -> Vec<String> {
    let names: Vec<String> = std::fs::read(root.join("skills/catalog.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|catalog| {
            catalog.get("skills")?.as_array().map(|skills| {
                skills
                    .iter()
                    .filter_map(|skill| skill.get("name")?.as_str().map(str::to_owned))
                    .collect()
            })
        })
        .unwrap_or_default();
    let mut overlaps = Vec::new();
    for host in HOSTS {
        let base = target.join(host).join("skills");
        for name in &names {
            if std::fs::symlink_metadata(base.join(name)).is_ok() {
                overlaps.push(format!("{host}/skills/{name}"));
            }
        }
    }
    overlaps
}

pub(super) async fn worktree_status(
    worktree: crate::source_control::git::RegisteredWorktree,
) -> TargetWorktree {
    TargetWorktree {
        dirty: gated(dirty_files(&worktree.path))
            .await
            .map_or(true, |files| !files.is_empty()),
        path: worktree.path.to_string_lossy().into_owned(),
        branch: worktree.branch,
        revision: worktree.revision,
    }
}

pub(super) async fn target_status(root: &Path, project: &orbyn_contracts::Project) -> TargetStatus {
    let path = Path::new(&project.path);
    let mut status = TargetStatus {
        project_id: Some(project.id.clone()),
        path: project.path.clone(),
        git_root: None,
        revision: None,
        branch: None,
        dirty: false,
        worktrees: Vec::new(),
        instructions: Vec::new(),
        same_name_skills: Vec::new(),
        problem: None,
    };
    match gated(check_target(root, path)).await {
        Ok(checked) => {
            status.git_root = is_git_repo(path).then(|| checked.to_string_lossy().into_owned());
        }
        Err(error) => {
            status.problem = Some(error.to_string());
            return status;
        }
    }
    let (revision, branch, dirty, worktrees) = tokio::join!(
        gated(head(path)),
        gated(branch_of(path)),
        gated(dirty_files(path)),
        gated(linked_worktrees(path))
    );
    status.revision = revision.ok();
    status.branch = branch;
    status.dirty = dirty.map_or(true, |files| !files.is_empty());
    status.instructions = INSTRUCTIONS
        .iter()
        .filter(|name| path.join(name).is_file())
        .map(|name| (*name).to_owned())
        .collect();
    status.same_name_skills = same_name_skills(root, path);
    let reads: Vec<_> = worktrees
        .unwrap_or_default()
        .into_iter()
        .map(worktree_status)
        .collect();
    status.worktrees = stream::iter(reads)
        .buffered(STATUS_PARALLEL)
        .collect()
        .await;
    status
}
