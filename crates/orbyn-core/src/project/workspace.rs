//! The one managed workspace: a library checkout whose ignored `repo/` holds every
//! target. Boundary checks use Git metadata only; nothing here runs project code,
//! and no file is ever written into a target. Library updates are fast-forward only
//! and happen only when asked for.

mod provision;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use futures_util::{StreamExt, stream};
use orbyn_contracts::{
    IncomingCommit, LibraryStatus, LibraryUpdateResult, TargetStatus, TargetWorktree,
    WorkspaceSetup, WorkspaceStatus,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{CoreError, Result};
use crate::source_control::git::{git, git_raw, is_git_repo, linked_worktrees, text};
use crate::store::{AuditRecord, Store};
use crate::util::{canonicalize, new_id};

pub const DEFAULT_LIBRARY_URL: &str = "https://github.com/orbyn-dev/orbyn-fullstack-skills";
const STATE_KEY: &str = "workspace";
const INSTRUCTIONS: &[&str] = &[
    "AGENTS.md",
    "AGENT.md",
    "CLAUDE.md",
    ".cursorrules",
    "codex.md",
    "CONTRIBUTING.md",
    "SECURITY.md",
];
const HOSTS: &[&str] = &[".agents", ".claude", ".cursor"];
/// Skill link directories that must materialize for native discovery.
const LINK_ROOTS: &[&str] = &[".claude/skills", ".agents/skills"];
const CLONE_SYMLINKS: &str = "core.symlinks=true";
/// Maximum path arguments per Git invocation when verifying or restoring skill links,
/// staying well below Windows command-line length limits.
const REPAIR_CHUNK_SIZE: usize = 64;
/// How long a computed status answers repeat requests before it is read again in the
/// background. Every Git call behind it is local, but a registered checkout with many
/// worktrees costs seconds to read, so a request never waits for that read when an
/// earlier answer exists.
const STATUS_FRESH: Duration = Duration::from_secs(15);
/// Past this, an earlier status is no longer shown without waiting for a new one. A window
/// reads again on `data_changed`, but it may have missed one, so this stays short.
const STATUS_MAX_AGE: Duration = Duration::from_secs(60);
/// Checkouts and worktrees read at the same time.
const STATUS_PARALLEL: usize = 6;
/// Git processes a status read has running at once, across all its checkouts and
/// worktrees: each holds a few file descriptors, and a desktop app's soft limit is low.
const STATUS_GIT_PROCESSES: usize = 6;

fn status_git() -> &'static tokio::sync::Semaphore {
    static GATE: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    GATE.get_or_init(|| tokio::sync::Semaphore::new(STATUS_GIT_PROCESSES))
}

/// Runs one Git read of a status once a slot is free. Git itself is started with
/// `GIT_OPTIONAL_LOCKS=0`, so a background read never takes the index lock an agent's
/// commit needs.
async fn gated<T>(read: impl std::future::Future<Output = T>) -> T {
    let _slot = status_git().acquire().await;
    read.await
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Rollback {
    from: String,
    to: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct WorkspaceState {
    root: PathBuf,
    adopted: bool,
    url: Option<String>,
    rollback: Option<Rollback>,
    /// The revision of the snapshot this still is, until a clone replaces it.
    #[serde(default)]
    snapshot: Option<String>,
}

pub struct Workspace {
    store: Arc<Store>,
    data_dir: PathBuf,
    default_url: String,
    /// The folder of the library snapshot that ships with the app.
    bundle: Option<PathBuf>,
    /// One replacement at a time, whoever started it.
    upgrading: tokio::sync::Mutex<()>,
    /// Serializes self-healing of missing tracked skill symlinks and library moves
    /// so concurrent reads and moves never race on `.git/index.lock` or `.git/config.lock`.
    repairing: tokio::sync::Mutex<()>,
    /// A replacement waits for library readers and their child processes to finish.
    library_access: tokio::sync::RwLock<()>,
    #[cfg(test)]
    replacement_ready: tokio::sync::Notify,
    upgrade_wake: tokio::sync::Notify,
    idle_poll: std::time::Duration,
    state: RwLock<Option<WorkspaceState>>,
    /// True while the library is moving. Admission takes this lock too, so a run
    /// and an update can never slip past each other's check.
    moving: Mutex<bool>,
    /// Worktree folders a cleanup pass is about to remove. Admission refuses a run in one.
    removing: Mutex<Vec<PathBuf>>,
    /// Set from an app install until exit, or until the install fails.
    installing: AtomicBool,
    /// The last computed status per set of projects; dropped when the library or its
    /// position changes. An invalidation also keeps a slow read that began before it
    /// from storing.
    status_reads: crate::util::swr::Swr<WorkspaceStatus>,
    /// Counts the changes to the library itself (setup, a fetch, an update, a rollback),
    /// for what shows its state, such as the update status.
    library_changes: tokio::sync::watch::Sender<u64>,
}

fn refused(message: impl Into<String>) -> CoreError {
    CoreError::WorkspaceRefused(message.into())
}

/// Removes a file, symlink, or directory tree without EVER following symlinks.
/// If `path` or any descendant is a symlink, only the symlink itself is unlinked;
/// its target is never inspected, traversed, or modified.
pub(crate) fn remove_path_no_follow(path: &Path) -> std::io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let kind = meta.file_type();
    if kind.is_symlink() {
        return unlink_symlink(path);
    }
    if kind.is_dir() {
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            remove_path_no_follow(&entry.path())?;
        }
        return match std::fs::remove_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
    }
    remove_regular_file(path)
}

fn unlink_symlink(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        #[cfg(windows)]
        Err(_) => match std::fs::remove_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        },
        #[cfg(not(windows))]
        Err(error) => Err(error),
    }
}

fn remove_regular_file(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        #[cfg(windows)]
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            if let Ok(meta) = std::fs::symlink_metadata(path) {
                let mut perms = meta.permissions();
                if perms.readonly() {
                    // Clearing the read-only attribute widens write access, which clippy warns
                    // about. rustc 1.85 and earlier refused a delete of a read-only file, which
                    // is what this fallback was written for. From rustc 1.86 (this crate's floor
                    // is 1.90) `fs::remove_file` deletes a read-only file itself, through the
                    // platform's ignore-readonly disposition, and leaves the attribute in place.
                    // Only a delete refused with PermissionDenied for another reason then reaches
                    // the clear, where it cannot make the retry succeed; a sharing violation is
                    // Uncategorized and does not match the guard. The wider mode outlives the call
                    // only when that retry fails, on the file the caller asked to remove.
                    #[allow(clippy::permissions_set_readonly_false)]
                    perms.set_readonly(false);
                    let _ = std::fs::set_permissions(path, perms);
                }
            }
            match std::fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(err) => Err(err),
            }
        }
        Err(error) => Err(error),
    }
}

/// Refuses a path with a symlink anywhere along it.
pub fn real_path(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Err(refused("Use an absolute path."));
    }
    let mut walked = PathBuf::new();
    for part in path.components() {
        walked.push(part);
        if std::fs::symlink_metadata(&walked).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(refused(format!(
                "{} is a symlink, which is not supported here.",
                walked.display()
            )));
        }
    }
    canonicalize(path).map_err(|_| refused(format!("{} does not exist.", path.display())))
}

async fn is_ignored(root: &Path, relative: &str) -> Result<bool> {
    let output = git_raw(
        root,
        &["check-ignore", "--no-index", "--quiet", "--", relative],
    )
    .await?;
    Ok(output.status.success())
}

async fn top_level(path: &Path) -> Result<PathBuf> {
    let root = git(path, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|_| refused(format!("{} is not a Git checkout.", path.display())))?;
    canonicalize(Path::new(&text(&root))).map_err(Into::into)
}

/// The library boundary: a real Git root with its catalog, policy and an ignored,
/// untracked `repo/`.
pub async fn validate_library(path: &Path) -> Result<PathBuf> {
    let root = real_path(path)?;
    if top_level(&root).await? != root {
        return Err(refused("Choose the library's Git root."));
    }
    if !root.join("skills/catalog.json").is_file() || !root.join("AGENTS.md").is_file() {
        return Err(refused("That folder is not a complete skills library."));
    }
    let repo = root.join("repo");
    if let Ok(meta) = std::fs::symlink_metadata(&repo)
        && !meta.is_dir()
    {
        return Err(refused("repo/ must be a real directory."));
    }
    if !git(&root, &["ls-files", "-z", "--", "repo"])
        .await?
        .is_empty()
    {
        return Err(refused("The library must not track anything under repo/."));
    }
    if !is_ignored(&root, "repo/__workspace_probe__/file").await? {
        return Err(refused("The library must ignore repo/."));
    }
    Ok(root)
}

/// A project folder and whether Git tracks it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectRoot {
    pub path: PathBuf,
    pub is_git: bool,
}

/// Refuses the library, anything inside it and anything containing it. `repo/` is
/// the one exception: its children are independent repositories, not the library.
pub fn guard_library(root: &Path, candidate: &Path) -> Result<()> {
    if root.starts_with(candidate) {
        return Err(refused(
            "This is the skills library, or a folder containing it.",
        ));
    }
    let repo = root.join("repo");
    let nested = candidate.starts_with(&repo) && candidate != repo;
    if candidate.starts_with(root) && !nested {
        return Err(refused("This folder is inside the skills library."));
    }
    Ok(())
}

/// The nested layout's rules, for a folder under `repo/`: its own Git root, with
/// its Git data inside `repo/`, and hidden from the library by its ignore rules.
async fn check_nested(root: &Path, target: &Path) -> Result<()> {
    let repo = root.join("repo");
    if top_level(target).await? != target {
        return Err(refused("Choose the project's Git root."));
    }
    let common = git(
        target,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    let common = canonicalize(Path::new(&text(&common)))?;
    if !common.starts_with(&repo) {
        return Err(refused(
            "This checkout's Git data is outside the workspace.",
        ));
    }
    let relative = target
        .strip_prefix(root)
        .map_err(|error| CoreError::Internal(error.to_string()))?
        .to_string_lossy()
        .replace('\\', "/");
    if !is_ignored(root, &relative).await? {
        return Err(refused("The library's ignore rules expose this checkout."));
    }
    Ok(())
}

/// Resolves a folder to register in place, retaining its real selected path.
/// Both the path and its enclosing Git root
/// must clear the library, and so must a linked worktree's primary clone. Only Git
/// metadata is read, so no project code runs.
pub async fn resolve_project(root: &Path, path: &Path) -> Result<ProjectRoot> {
    if !path.is_absolute() {
        return Err(refused("Use an absolute path."));
    }
    let real =
        canonicalize(path).map_err(|_| refused(format!("{} does not exist.", path.display())))?;
    if !real.is_dir() {
        return Err(refused(format!("{} is not a folder.", real.display())));
    }
    guard_library(root, &real)?;
    let Ok(top) = top_level(&real).await else {
        return Ok(ProjectRoot {
            path: real,
            is_git: false,
        });
    };
    guard_library(root, &top)?;
    let common = git(
        &top,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    let primary = canonicalize(Path::new(&text(&common)))?
        .parent()
        .map(Path::to_path_buf);
    if primary.as_deref() == Some(root) {
        return Err(refused("This is a worktree of the skills library."));
    }
    if top.starts_with(root) {
        check_nested(root, &top).await?;
    }
    Ok(ProjectRoot {
        path: real,
        is_git: true,
    })
}

/// A thread's checkout, checked again before each run because a folder can change
/// between runs. Returns its real path.
pub async fn check_target(root: &Path, target: &Path) -> Result<PathBuf> {
    let real = canonicalize(target)
        .map_err(|_| refused(format!("{} does not exist.", target.display())))?;
    resolve_project(root, &real).await?;
    Ok(real)
}

/// True when every skill entry under the host link roots is a real link. Windows
/// without Developer Mode leaves plain text files instead.
pub fn native_skills_available(root: &Path) -> bool {
    LINK_ROOTS.iter().all(|links| {
        let Ok(entries) = std::fs::read_dir(root.join(links)) else {
            return false;
        };
        let mut seen = false;
        for entry in entries.flatten() {
            seen = true;
            let is_link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
            if !is_link || !entry.path().join("SKILL.md").is_file() {
                return false;
            }
        }
        seen
    })
}

async fn head(root: &Path) -> Result<String> {
    Ok(text(&git(root, &["rev-parse", "HEAD"]).await?))
}

async fn dirty_files(root: &Path) -> Result<Vec<String>> {
    let status = git(root, &["status", "--porcelain"]).await?;
    Ok(String::from_utf8_lossy(&status)
        .lines()
        .map(str::to_owned)
        .collect())
}

/// True when `path` is a tracked skill link under a dot-prefixed host directory
/// such as `.agents/skills/architect`, `.claude/skills/how`, `.junie/skills/tdd`,
/// or `.kiro/skills/plan`.
fn is_skill_link_path(path: &str) -> bool {
    let mut parts = path.split('/');
    let Some(host) = parts.next() else {
        return false;
    };
    if !host.starts_with('.') || host == "." || host == ".." || host == ".git" {
        return false;
    }
    if parts.next() != Some("skills") {
        return false;
    }
    let mut has_tail = false;
    for part in parts {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
        has_tail = true;
    }
    has_tail
}

/// Restores tracked `120000` skill symlinks that are missing from the working tree
/// (`" D"` in `git status --porcelain -z`) in a managed library checkout.
///
/// Real user edits (modified files, untracked files, staged deletions, plain files
/// replacing symlinks on Windows without Developer Mode, or deleted non-symlink files)
/// are never touched.
async fn repair_missing_skill_links(root: &Path) -> Result<usize> {
    if !root.join(".git").exists() {
        return Ok(0);
    }
    let status = git(root, &["status", "--porcelain", "-z"]).await?;
    let mut candidates = Vec::new();
    let mut entries = status.split(|&b| b == 0);
    while let Some(entry) = entries.next() {
        if entry.len() < 4 || entry[2] != b' ' {
            continue;
        }
        let x = entry[0];
        let y = entry[1];
        if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
            // Porcelain v1 `-z` emits a second NUL-terminated original path for renames/copies.
            let _ = entries.next();
        }
        if x == b' '
            && y == b'D'
            && let Ok(path) = std::str::from_utf8(&entry[3..])
            && is_skill_link_path(path)
        {
            candidates.push(path.to_owned());
        }
    }
    if candidates.is_empty() {
        return Ok(0);
    }

    let candidate_set: std::collections::HashSet<&str> =
        candidates.iter().map(String::as_str).collect();
    let mut verified = Vec::new();
    for chunk in candidates.chunks(REPAIR_CHUNK_SIZE) {
        let mut args = Vec::with_capacity(6 + chunk.len());
        args.extend(["--literal-pathspecs", "ls-tree", "-r", "-z", "HEAD", "--"]);
        args.extend(chunk.iter().map(String::as_str));
        let tree = git(root, &args).await?;
        for entry in tree.split(|&b| b == 0) {
            if entry.is_empty() {
                continue;
            }
            let Some(tab) = entry.iter().position(|&b| b == b'\t') else {
                continue;
            };
            let meta = &entry[..tab];
            let path_bytes = &entry[tab + 1..];
            if meta.starts_with(b"120000 ")
                && let Ok(path) = std::str::from_utf8(path_bytes)
                && candidate_set.contains(path)
            {
                verified.push(path.to_owned());
            }
        }
    }
    if verified.is_empty() {
        return Ok(0);
    }

    if cfg!(unix)
        && let Err(error) = git(root, &["config", "--local", "core.symlinks", "true"]).await
    {
        tracing::warn!(
            root = %root.display(),
            error = %error,
            "could not persist core.symlinks=true before repairing skill links"
        );
    }
    for chunk in verified.chunks(REPAIR_CHUNK_SIZE) {
        let mut args = Vec::with_capacity(7 + chunk.len());
        args.push("--literal-pathspecs");
        if cfg!(unix) {
            args.extend(["-c", CLONE_SYMLINKS]);
        }
        args.extend(["checkout", "HEAD", "--"]);
        args.extend(chunk.iter().map(String::as_str));
        git(root, &args).await?;
    }
    tracing::info!(
        root = %root.display(),
        restored = verified.len(),
        "repaired missing tracked skill symlinks in managed library"
    );
    Ok(verified.len())
}

async fn branch_of(root: &Path) -> Option<String> {
    let name = git(root, &["symbolic-ref", "--short", "-q", "HEAD"])
        .await
        .ok()?;
    Some(text(&name))
}

async fn upstream_of(root: &Path) -> Option<String> {
    let name = git(root, &["rev-parse", "--abbrev-ref", "@{upstream}"])
        .await
        .ok()?;
    Some(text(&name))
}

async fn ahead_behind(root: &Path) -> Result<(u32, u32)> {
    let counts = git(
        root,
        &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
    )
    .await?;
    let counts = text(&counts);
    let mut parts = counts.split_whitespace().map(|n| n.parse().unwrap_or(0));
    Ok((parts.next().unwrap_or(0), parts.next().unwrap_or(0)))
}

async fn incoming(root: &Path) -> Result<Vec<IncomingCommit>> {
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
    pub fn new(
        store: Arc<Store>,
        data_dir: PathBuf,
        default_url: String,
        bundle: Option<PathBuf>,
    ) -> Result<Self> {
        let state = store
            .setting(STATE_KEY)?
            .and_then(|text| serde_json::from_str(&text).ok());
        Ok(Self {
            store,
            data_dir,
            default_url,
            bundle,
            upgrading: tokio::sync::Mutex::new(()),
            repairing: tokio::sync::Mutex::new(()),
            library_access: tokio::sync::RwLock::new(()),
            #[cfg(test)]
            replacement_ready: tokio::sync::Notify::new(),
            upgrade_wake: tokio::sync::Notify::new(),
            idle_poll: provision::idle_poll(),
            state: RwLock::new(state),
            moving: Mutex::new(false),
            removing: Mutex::new(Vec::new()),
            installing: AtomicBool::new(false),
            status_reads: crate::util::swr::Swr::new(STATUS_FRESH, STATUS_MAX_AGE, 8),
            library_changes: tokio::sync::watch::channel(0).0,
        })
    }

    async fn repair_managed_skill_links(&self, state: &WorkspaceState) -> Result<usize> {
        if state.adopted {
            return Ok(0);
        }
        let _guard = self.repairing.lock().await;
        repair_missing_skill_links(&state.root).await
    }

    fn current(&self) -> Option<WorkspaceState> {
        self.state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Metadata readers of registered checkouts under repo/ also keep a library
    /// replacement from moving their working directories while Git is alive.
    pub(crate) async fn library_reader(&self) -> tokio::sync::RwLockReadGuard<'_, ()> {
        self.library_access.read().await
    }

    /// Forgets the cached status so the next read looks at Git again. Callers that
    /// change a checkout (setup, update, rollback, a project's own Git actions) use it.
    /// The drop is silent: every write request calls it, and a window that sent the write
    /// reads again by itself. A change to the library itself uses `library_changed`.
    pub fn invalidate_status(&self) {
        self.status_reads.invalidate_all();
    }

    /// The library changed (setup, a fetch, an update, a rollback): drops the status,
    /// tells the windows and wakes what follows library changes.
    fn library_changed(&self) {
        self.invalidate_status();
        self.library_changes.send_modify(|count| *count += 1);
        self.status_reads.announce("workspace");
    }

    /// The number of library changes so far.
    pub fn library_epoch(&self) -> u64 {
        *self.library_changes.borrow()
    }

    pub fn subscribe_library(&self) -> tokio::sync::watch::Receiver<u64> {
        self.library_changes.subscribe()
    }

    pub fn set_notify(&self, notify: &crate::util::swr::Notify) {
        self.status_reads.set_notify(notify.clone());
    }

    fn save(&self, state: WorkspaceState) -> Result<()> {
        self.library_changed();
        self.store
            .set_setting(STATE_KEY, &serde_json::to_string(&state)?)?;
        *self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(state);
        Ok(())
    }

    pub fn root(&self) -> Result<PathBuf> {
        self.current()
            .map(|state| state.root)
            .ok_or(CoreError::WorkspaceRequired)
    }

    pub fn repo_dir(&self) -> Result<PathBuf> {
        Ok(self.root()?.join("repo"))
    }

    fn audit(&self, action: &str, target: &str, detail: Value) -> Result<()> {
        self.store.append_audit(&AuditRecord {
            actor: "user".into(),
            action: action.to_owned(),
            target: target.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail,
        })?;
        Ok(())
    }

    /// Nothing needs this: the library is always there. Adopting uses a checkout the
    /// person chose, leaving it where it is apart from its ignored `repo/`, and can be
    /// done at any time no run is active. A URL, or nothing, asks for the clone now
    /// rather than whenever the background attempt next gets to it.
    pub async fn setup(&self, request: WorkspaceSetup) -> Result<WorkspaceStatus> {
        if request.url.is_some() && request.adopt_path.is_some() {
            return Err(CoreError::Invalid(
                "Choose a URL or a folder, not both.".into(),
            ));
        }
        if let Some(path) = request.adopt_path {
            return self.adopt(Path::new(&path)).await;
        }
        let state = match self.current() {
            Some(mut state) if state.snapshot.is_some() => {
                state.url = request.url.or(state.url);
                self.save(state)?;
                self.upgrade_snapshot(false).await?;
                return self.compute_status(&[]).await;
            }
            Some(_) if request.url.is_none() => return self.compute_status(&[]).await,
            Some(_) => {
                return Err(CoreError::Invalid(
                    "The library is already a clone. Adopt a folder to use another.".into(),
                ));
            }
            None => {
                let url = request.url.unwrap_or_else(|| self.default_url.clone());
                self.clone_library(&url).await?
            }
        };
        self.install_state(state).await
    }

    async fn adopt(&self, path: &Path) -> Result<WorkspaceStatus> {
        let root = validate_library(path).await?;
        if !self.store.active_runs()?.is_empty() {
            return Err(CoreError::RunsActive);
        }
        self.install_state(WorkspaceState {
            root,
            adopted: true,
            url: None,
            rollback: None,
            snapshot: None,
        })
        .await
    }

    async fn install_state(&self, state: WorkspaceState) -> Result<WorkspaceStatus> {
        std::fs::create_dir_all(state.root.join("repo"))?;
        // Recheck: a concurrent writer could have changed the boundary.
        validate_library(&state.root).await?;
        self.audit(
            "workspace.setup",
            &state.root.to_string_lossy(),
            json!({ "adopted": state.adopted, "url": state.url }),
        )?;
        self.save(state)?;
        self.compute_status(&[]).await
    }

    async fn clone_library(&self, url: &str) -> Result<WorkspaceState> {
        if url.starts_with('-') {
            return Err(CoreError::Invalid("That URL is not valid.".into()));
        }
        let data = canonicalize(&self.data_dir)?;
        let root = data.join("workspace");
        if root.exists() {
            return Err(CoreError::Invalid(format!(
                "{} already exists.",
                root.display()
            )));
        }
        let staging = data.join(format!(".workspace-{}", new_id()));
        let staging_text = staging.to_string_lossy().into_owned();
        let clone_args = if cfg!(unix) {
            ["clone", "-c", CLONE_SYMLINKS, "--", url, &staging_text]
        } else {
            ["-c", CLONE_SYMLINKS, "clone", "--", url, &staging_text]
        };
        let cloned = git(&data, &clone_args).await;
        let checked = match cloned {
            Ok(_) => validate_library(&staging).await.map(|_| ()),
            Err(error) => Err(error),
        };
        if let Err(error) = checked {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error);
        }
        std::fs::rename(&staging, &root)?;
        Ok(WorkspaceState {
            root,
            adopted: false,
            url: Some(url.to_owned()),
            rollback: None,
            snapshot: None,
        })
    }

    /// The upstream revision as last fetched.
    pub async fn upstream_revision(&self) -> Option<String> {
        let _reader = self.library_access.read().await;
        let root = self.root().ok()?;
        upstream_of(&root).await?;
        git(&root, &["rev-parse", "@{upstream}"])
            .await
            .ok()
            .map(|sha| text(&sha))
    }

    /// Reads the library's identity for prompts and the skills view.
    pub async fn identity(&self) -> Result<(String, bool)> {
        let _reader = self.library_access.read().await;
        let state = self.current().ok_or(CoreError::WorkspaceRequired)?;
        let in_git = state.root.join(".git").exists();
        let mut dirty = in_git && !dirty_files(&state.root).await?.is_empty();
        if dirty && !state.adopted {
            match self.repair_managed_skill_links(&state).await {
                Ok(restored) if restored > 0 => {
                    self.invalidate_status();
                    dirty = !dirty_files(&state.root).await?.is_empty();
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(
                        root = %state.root.display(),
                        error = %error,
                        "could not repair missing skill symlinks while reading library identity"
                    );
                }
            }
        }
        Ok((revision_of(&state).await?, dirty))
    }

    /// Runs `admit` while the library cannot start moving.
    pub fn admit_with<T>(&self, admit: impl FnOnce() -> Result<T>) -> Result<T> {
        let moving = self.moving_lock();
        if self.installing.load(Ordering::SeqCst) {
            return Err(CoreError::Updating);
        }
        if *moving {
            return Err(CoreError::RunsActive);
        }
        admit()
    }

    /// Fences a worktree folder against new runs until the guard drops. It waits for an admission
    /// already under way, so a run admitted before the fence is visible to the caller's next read.
    pub fn fence_removal(&self, root: &Path) -> RemovalFence<'_> {
        let _moving = self.moving_lock();
        self.removing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(root.to_owned());
        RemovalFence {
            workspace: self,
            root: root.to_owned(),
        }
    }

    /// Refuses a run whose folder is inside a worktree being removed. Called under admission.
    pub fn check_not_removing(&self, cwd: &Path) -> Result<()> {
        let cwd = crate::util::canonicalize(cwd).unwrap_or_else(|_| cwd.to_owned());
        let fenced = self
            .removing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|root| cwd.starts_with(root));
        if fenced {
            return Err(CoreError::Invalid(
                "This worktree is being removed by cleanup. Try again in a moment.".into(),
            ));
        }
        Ok(())
    }

    /// Holds admission for an app install. Taken under the admission lock, so a
    /// run cannot start between this check and the hold.
    pub fn hold_for_install(&self) -> Result<()> {
        let _moving = self.moving_lock();
        if !self.store.active_runs()?.is_empty() {
            return Err(CoreError::RunsActive);
        }
        self.installing.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub fn release_install(&self) {
        self.installing.store(false, Ordering::SeqCst);
    }

    /// Resets the managed skills library inside `data_dir/workspace` and provisions
    /// a fresh library in its place. Any non-empty real `workspace/repo/` directory
    /// is preserved intact across the reset and restored into the fresh library.
    /// Never follows symlinks and never touches an adopted external workspace.
    pub(crate) async fn reset_for_app_reset(&self) -> Result<bool> {
        let _upgrading = self.upgrading.lock().await;
        let _library = self.library_access.write().await;
        let _repairing = self.repairing.lock().await;

        *self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.invalidate_status();

        let data = canonicalize(&self.data_dir).unwrap_or_else(|_| self.data_dir.clone());
        let root = data.join("workspace");
        let mut preserved_repos = false;
        let mut held_repo: Option<PathBuf> = None;

        match std::fs::symlink_metadata(&root) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(meta) if meta.file_type().is_symlink() || !meta.file_type().is_dir() => {
                remove_path_no_follow(&root)?;
            }
            Ok(_) => {
                let repo = root.join("repo");
                if let Ok(repo_meta) = std::fs::symlink_metadata(&repo)
                    && repo_meta.file_type().is_dir()
                    && std::fs::read_dir(&repo)?.next().is_some()
                {
                    let keep = data.join(format!(".reset-keep-repo-{}", new_id()));
                    std::fs::rename(&repo, &keep)?;
                    preserved_repos = true;
                    held_repo = Some(keep);
                }
                if let Err(error) = remove_path_no_follow(&root) {
                    if let Some(keep) = held_repo {
                        let _ = std::fs::create_dir_all(&root);
                        let _ = std::fs::remove_dir(root.join("repo"));
                        let _ = std::fs::rename(&keep, root.join("repo"));
                    }
                    return Err(error.into());
                }
            }
        }

        let provisioned = self.provision().await;
        if let Some(keep) = held_repo {
            if provisioned.is_ok() {
                let new_repo = root.join("repo");
                match std::fs::remove_dir(&new_repo) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        let _ = std::fs::rename(&keep, &new_repo);
                        return Err(error.into());
                    }
                }
                std::fs::rename(&keep, &new_repo)?;
            } else {
                // Best-effort restore so user checkouts are never stranded if provisioning fails.
                let _ = std::fs::create_dir_all(&root);
                let _ = std::fs::remove_dir(root.join("repo"));
                let _ = std::fs::rename(&keep, root.join("repo"));
            }
        }
        provisioned?;
        self.library_changed();
        Ok(preserved_repos)
    }

    fn moving_lock(&self) -> std::sync::MutexGuard<'_, bool> {
        self.moving
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Takes the library for a move: refuses local edits and any active run.
    async fn begin_move(&self, state: &WorkspaceState) -> Result<MoveGuard<'_>> {
        let _repairing = self.repairing.lock().await;
        let root = &state.root;
        let mut dirty = !dirty_files(root).await?.is_empty();
        if dirty && !state.adopted {
            match repair_missing_skill_links(root).await {
                Ok(restored) if restored > 0 => {
                    dirty = !dirty_files(root).await?.is_empty();
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(
                        root = %root.display(),
                        error = %error,
                        "could not repair missing skill symlinks before moving library"
                    );
                }
            }
        }
        if dirty {
            return Err(CoreError::LibraryDirty(
                "The library has local edits. Commit or move them first.".into(),
            ));
        }
        let mut moving = self.moving_lock();
        if *moving || !self.store.active_runs()?.is_empty() {
            return Err(CoreError::RunsActive);
        }
        *moving = true;
        Ok(MoveGuard {
            workspace: self,
            _repairing,
        })
    }

    /// Fetches only: the merge is a separate, explicit step.
    pub async fn fetch(&self) -> Result<Vec<IncomingCommit>> {
        let _reader = self.library_access.read().await;
        self.fetch_unlocked().await
    }

    // The caller already holds library_access. Reacquiring a read lock could wait
    // behind a queued writer while that writer waits for the caller's first lock.
    async fn fetch_unlocked(&self) -> Result<Vec<IncomingCommit>> {
        let root = self.root()?;
        if upstream_of(&root).await.is_none() {
            self.wake_upgrade();
            return Ok(Vec::new());
        }
        git(&root, &["fetch", "--quiet", "--no-recurse-submodules"]).await?;
        incoming(&root).await
    }

    /// The library's position against what was last fetched, without a fetch.
    pub async fn local_position(&self) -> Result<(u32, u32, Vec<IncomingCommit>)> {
        let _reader = self.library_access.read().await;
        let root = self.root()?;
        if upstream_of(&root).await.is_none() {
            return Ok((0, 0, Vec::new()));
        }
        let (ahead, behind) = ahead_behind(&root).await?;
        Ok((ahead, behind, incoming(&root).await?))
    }

    /// Fetches, and with `apply` fast-forwards. Local edits are never touched.
    pub async fn update(&self, apply: bool) -> Result<LibraryUpdateResult> {
        let _reader = self.library_access.read().await;
        let root = self.root()?;
        let pending = self.fetch_unlocked().await?;
        self.library_changed();
        let state = self.current().ok_or(CoreError::WorkspaceRequired)?;
        let revision = revision_of(&state).await?;
        if !apply || pending.is_empty() {
            return Ok(LibraryUpdateResult {
                applied: false,
                previous_revision: None,
                revision,
                incoming: pending,
            });
        }
        let _guard = self.begin_move(&state).await?;
        let (ahead, _) = ahead_behind(&root).await?;
        if ahead > 0 {
            return Err(CoreError::NotFastForward(
                "The library has its own commits, so it cannot fast-forward.".into(),
            ));
        }
        self.audit(
            "workspace.update",
            &root.to_string_lossy(),
            json!({ "from": revision, "incoming": pending.len() }),
        )?;
        let merge_args: &[&str] = if cfg!(unix) && !state.adopted {
            &[
                "-c",
                CLONE_SYMLINKS,
                "merge",
                "--ff-only",
                "--quiet",
                "@{upstream}",
            ]
        } else {
            &["merge", "--ff-only", "--quiet", "@{upstream}"]
        };
        git(&root, merge_args).await?;
        let updated = head(&root).await?;
        self.audit(
            "workspace.update.result",
            &root.to_string_lossy(),
            json!({ "to": updated }),
        )?;
        if let Some(mut state) = self.current() {
            state.rollback = Some(Rollback {
                from: revision.clone(),
                to: updated.clone(),
            });
            self.save(state)?;
        }
        Ok(LibraryUpdateResult {
            applied: true,
            previous_revision: Some(revision),
            revision: updated,
            incoming: pending,
        })
    }

    /// Returns to the revision before the last update, only from exactly where
    /// that update left the library. `reset --keep` refuses to lose local work.
    pub async fn rollback(&self) -> Result<LibraryUpdateResult> {
        let _reader = self.library_access.read().await;
        let root = self.root()?;
        let state = self.current().ok_or(CoreError::WorkspaceRequired)?;
        let rollback = state
            .rollback
            .clone()
            .ok_or_else(|| CoreError::Invalid("There is no update to roll back.".into()))?;
        let _guard = self.begin_move(&state).await?;
        let revision = head(&root).await?;
        if revision != rollback.to {
            return Err(CoreError::NotFastForward(
                "The library moved since that update, so rolling back could lose work.".into(),
            ));
        }
        self.audit(
            "workspace.rollback",
            &root.to_string_lossy(),
            json!({ "from": revision, "to": rollback.from }),
        )?;
        let reset_args: &[&str] = if cfg!(unix) && !state.adopted {
            &[
                "-c",
                CLONE_SYMLINKS,
                "reset",
                "--keep",
                "--quiet",
                &rollback.from,
            ]
        } else {
            &["reset", "--keep", "--quiet", &rollback.from]
        };
        git(&root, reset_args).await?;
        let mut state = state;
        state.rollback = None;
        self.save(state)?;
        Ok(LibraryUpdateResult {
            applied: true,
            previous_revision: Some(revision),
            revision: rollback.from,
            incoming: Vec::new(),
        })
    }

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

    async fn compute_status(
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
            library_status(&state),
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

struct MoveGuard<'a> {
    workspace: &'a Workspace,
    _repairing: tokio::sync::MutexGuard<'a, ()>,
}

impl Drop for MoveGuard<'_> {
    fn drop(&mut self) {
        *self.workspace.moving_lock() = false;
    }
}

/// What the library is, in the upstream's terms: a snapshot's own commit is local.
async fn revision_of(state: &WorkspaceState) -> Result<String> {
    match &state.snapshot {
        Some(revision) => Ok(revision.clone()),
        None => head(&state.root).await,
    }
}

fn fallback_problem_message() -> String {
    if cfg!(windows) {
        "Skill links did not materialize, so engines use the MCP skill route. On Windows, \
         enable Developer Mode and set core.symlinks to true, then clone again."
            .to_owned()
    } else {
        "Skill links did not materialize, so engines use the MCP skill route.".to_owned()
    }
}

async fn library_status(state: &WorkspaceState) -> LibraryStatus {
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

fn same_name_skills(root: &Path, target: &Path) -> Vec<String> {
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

async fn worktree_status(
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

async fn target_status(root: &Path, project: &orbyn_contracts::Project) -> TargetStatus {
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

/// Keeps a worktree folder closed to new runs. See [`Workspace::fence_removal`].
pub struct RemovalFence<'a> {
    workspace: &'a Workspace,
    root: PathBuf,
}

impl Drop for RemovalFence<'_> {
    fn drop(&mut self) {
        let mut removing = self
            .workspace
            .removing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(at) = removing.iter().position(|root| *root == self.root) {
            removing.swap_remove(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{TempDir, library, link_dir, run_git};

    async fn service(dir: &TempDir) -> Arc<Workspace> {
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let store = Arc::new(Store::open(&data.join("db"), "e").unwrap());
        Arc::new(Workspace::new(store, data, DEFAULT_LIBRARY_URL.into(), None).unwrap())
    }

    fn adopt(path: &Path) -> WorkspaceSetup {
        WorkspaceSetup {
            url: None,
            adopt_path: Some(path.to_string_lossy().into_owned()),
        }
    }

    /// An upstream library and a clone of it set up as the workspace.
    async fn cloned(dir: &TempDir) -> (Arc<Workspace>, PathBuf) {
        let upstream = library(&dir.path().join("upstream"));
        let workspace = service(dir).await;
        workspace
            .setup(WorkspaceSetup {
                url: Some(upstream.to_string_lossy().into_owned()),
                adopt_path: None,
            })
            .await
            .unwrap();
        (workspace, upstream)
    }

    fn upstream_commit(upstream: &Path, name: &str) {
        std::fs::write(upstream.join(name), "new").unwrap();
        run_git(upstream, &["add", "."]);
        run_git(upstream, &["commit", "-q", "-m", name]);
    }

    #[tokio::test]
    async fn clone_lands_in_data_and_a_second_url_is_refused() {
        let dir = TempDir::new();
        let (workspace, _) = cloned(&dir).await;
        let root = workspace.root().unwrap();
        assert_eq!(
            root,
            canonicalize(&dir.path().join("data/workspace")).unwrap()
        );
        assert!(root.join("repo").is_dir());
        let again = workspace
            .setup(WorkspaceSetup {
                url: Some("elsewhere".into()),
                adopt_path: None,
            })
            .await;
        assert!(matches!(again, Err(CoreError::Invalid(_))));
    }

    #[tokio::test]
    async fn adoption_stays_in_place_and_validates_the_boundary() {
        let dir = TempDir::new();
        let path = library(&dir.path().join("mine"));
        let workspace = service(&dir).await;
        let status = workspace.setup(adopt(&path)).await.unwrap();
        let library = status.library.unwrap();
        assert!(library.adopted);
        assert_eq!(Path::new(&library.path), path);
        assert!(library.native_skills || cfg!(windows));
    }

    #[tokio::test]
    async fn adoption_refuses_incomplete_exposed_or_subdirectory_folders() {
        let dir = TempDir::new();
        let path = library(&dir.path().join("mine"));
        let workspace = service(&dir).await;
        let sub = workspace.setup(adopt(&path.join("skills"))).await;
        assert!(
            matches!(sub, Err(CoreError::WorkspaceRefused(_))),
            "{sub:?}"
        );

        std::fs::write(path.join(".gitignore"), "").unwrap();
        let exposed = workspace.setup(adopt(&path)).await;
        assert!(
            matches!(exposed, Err(CoreError::WorkspaceRefused(_))),
            "{exposed:?}"
        );

        std::fs::write(path.join(".gitignore"), "repo/\n").unwrap();
        std::fs::remove_file(path.join("AGENTS.md")).unwrap();
        let incomplete = workspace.setup(adopt(&path)).await;
        assert!(matches!(incomplete, Err(CoreError::WorkspaceRefused(_))));
    }

    #[tokio::test]
    async fn linked_roots_and_targets_are_refused() {
        let dir = TempDir::new();
        let path = library(&dir.path().join("mine"));
        let link = dir.path().join("link");
        link_dir(&path, &link);
        let workspace = service(&dir).await;
        let Err(CoreError::WorkspaceRefused(reason)) = workspace.setup(adopt(&link)).await else {
            panic!("a linked library root was not refused");
        };
        assert_eq!(
            reason,
            format!(
                "{} is a symlink, which is not supported here.",
                link.display()
            ),
            "the link itself is named, not only refused"
        );

        std::fs::create_dir_all(path.join("repo")).unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        run_git(&outside, &["init", "-q"]);
        let escape = path.join("repo/escape");
        link_dir(&outside, &escape);
        // A link is followed to its real folder, and the real folder is what counts.
        assert_eq!(
            check_target(&path, &escape).await.unwrap(),
            canonicalize(&outside).unwrap()
        );
    }

    /// The Windows twin of the symlinked root and target. A junction is a directory link that
    /// needs no symbolic-link privilege, and a reparse point is refused like a symlink, so the
    /// link's own path is never the registered root. A junction under `repo/` is followed to its
    /// real folder, and the real folder is what the boundary checks.
    #[cfg(windows)]
    #[tokio::test]
    async fn junctioned_roots_are_refused_and_targets_are_followed() {
        let dir = TempDir::new();
        let path = library(&dir.path().join("mine"));
        let link = dir.path().join("link");
        crate::testing::junction(&link, &path);
        let workspace = service(&dir).await;
        assert!(matches!(
            workspace.setup(adopt(&link)).await,
            Err(CoreError::WorkspaceRefused(_))
        ));

        std::fs::create_dir_all(path.join("repo")).unwrap();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        run_git(&outside, &["init", "-q"]);
        let escape = path.join("repo").join("escape");
        crate::testing::junction(&escape, &outside);
        assert_eq!(
            check_target(&path, &escape).await.unwrap(),
            canonicalize(&outside).unwrap()
        );
    }

    /// The Windows twin of a removal walk over a read-only file: the walk removes the file and
    /// the folder that holds it.
    ///
    /// Windows-only because the fallback in the walk is `#[cfg(windows)]`; on Unix a read-only
    /// file is deleted when its directory lets the entry be unlinked, so the same test would
    /// pass for a different reason. From rustc 1.86 `fs::remove_file` deletes a read-only file
    /// itself and leaves the attribute in place, so this pins the walk's contract rather than
    /// the fallback's clear; 1.85 and earlier returned `PermissionDenied` for the same call,
    /// which is what the fallback was written for.
    #[cfg(windows)]
    #[test]
    fn a_read_only_file_is_removed_by_the_walk() {
        let dir = TempDir::new();
        let tree = dir.path().join("tree");
        std::fs::create_dir(&tree).unwrap();
        let file = tree.join("read-only.txt");
        std::fs::write(&file, "keep").unwrap();
        let mut perms = std::fs::metadata(&file).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&file, perms).unwrap();
        assert!(
            std::fs::metadata(&file).unwrap().permissions().readonly(),
            "the fixture must start read-only"
        );

        remove_path_no_follow(&tree).unwrap();

        assert!(!file.exists(), "the read-only file is gone");
        assert!(!tree.exists(), "the walk removes the folder too");
    }

    /// A fixture can sit under a `TEMP` path whose name holds `&`, which cmd.exe splits a bare
    /// argument on: the junction helper must quote the paths it is given.
    #[test]
    fn a_link_is_created_under_a_folder_named_with_a_shell_character() {
        let dir = TempDir::new();
        let holder = dir.path().join("a&b");
        let target = holder.join("target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("probe.txt"), "here\n").unwrap();
        let link = holder.join("link");
        link_dir(&target, &link);
        assert_eq!(
            std::fs::read_to_string(link.join("probe.txt")).unwrap(),
            "here\n",
            "the link names the target folder"
        );
        crate::testing::unlink_dir(&link);
    }

    /// cmd.exe also expands `%NAME%` inside a quoted argument, which `mklink` needs, so a fixture under
    /// `a%USERNAME%b` would be linked as `a<user>b`: the junction helper must hand the paths over so that
    /// nothing expands them.
    #[test]
    fn a_link_is_created_under_a_folder_named_with_a_percent_expansion() {
        let dir = TempDir::new();
        let holder = dir.path().join("a%USERNAME%b");
        let target = holder.join("target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("probe.txt"), "here\n").unwrap();
        // The name the shell would expand to, so a link that expands is caught instead of only failing to link.
        let expanded = format!("a{}b", std::env::var("USERNAME").unwrap_or_default());
        std::fs::create_dir_all(dir.path().join(expanded)).unwrap();
        let link = holder.join("link");
        link_dir(&target, &link);
        assert_eq!(
            std::fs::read_to_string(link.join("probe.txt")).unwrap(),
            "here\n",
            "the link names the target folder, not an expanded name"
        );
        crate::testing::unlink_dir(&link);
    }

    #[tokio::test]
    async fn the_library_is_refused_from_every_side() {
        let dir = TempDir::new();
        let root = library(&dir.path().join("mine"));
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join("app/src")).unwrap();
        std::fs::create_dir_all(root.join("skills/how/inner")).unwrap();
        run_git(&repo.join("app"), &["init", "-q"]);
        run_git(
            &repo.join("app"),
            &["config", "user.email", "t@example.com"],
        );
        run_git(&repo.join("app"), &["config", "user.name", "T"]);
        run_git(
            &repo.join("app"),
            &["commit", "-q", "--allow-empty", "-m", "x"],
        );
        let nested = resolve_project(&root, &repo.join("app")).await.unwrap();
        assert_eq!(nested.path, repo.join("app"));

        for (bad, expected) in [
            (
                root.clone(),
                "This is the skills library, or a folder containing it.",
            ),
            (
                root.join("skills/how/inner"),
                "This folder is inside the skills library.",
            ),
            (repo.clone(), "This folder is inside the skills library."),
            (
                dir.path().to_path_buf(),
                "This is the skills library, or a folder containing it.",
            ),
        ] {
            let Err(CoreError::WorkspaceRefused(reason)) = resolve_project(&root, &bad).await
            else {
                panic!("{bad:?} was not refused");
            };
            assert_eq!(reason, expected, "{bad:?}");
        }

        // A folder in a repository keeps the selected physical scope.
        let picked = resolve_project(&root, &repo.join("app/src")).await.unwrap();
        assert_eq!(picked.path, repo.join("app/src"));
        assert!(picked.is_git);

        // Any folder outside is fine, in Git or not.
        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        assert!(!resolve_project(&root, &plain).await.unwrap().is_git);
        let Err(CoreError::WorkspaceRefused(reason)) =
            resolve_project(&root, Path::new("relative")).await
        else {
            panic!("a relative path was not refused");
        };
        assert_eq!(reason, "Use an absolute path.");

        // A link into the library is the library.
        let link = dir.path().join("link");
        link_dir(&root, &link);
        let Err(CoreError::WorkspaceRefused(reason)) = resolve_project(&root, &link).await else {
            panic!("a link to the library was not refused");
        };
        assert_eq!(
            reason,
            "This is the skills library, or a folder containing it."
        );

        // A linked worktree of the library is the library's history elsewhere.
        run_git(&root, &["config", "user.email", "t@example.com"]);
        run_git(&root, &["config", "user.name", "T"]);
        let worktree = dir.path().join("library-wt");
        run_git(
            &root,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "side",
                worktree.to_str().unwrap(),
            ],
        );
        let Err(CoreError::WorkspaceRefused(reason)) = resolve_project(&root, &worktree).await
        else {
            panic!("a worktree of the library was not refused");
        };
        assert_eq!(reason, "This is a worktree of the skills library.");

        // An external clone's worktree parked under repo/ keeps its Git data outside.
        let external = dir.path().join("external");
        std::fs::create_dir_all(&external).unwrap();
        run_git(&external, &["init", "-q"]);
        run_git(&external, &["config", "user.email", "t@example.com"]);
        run_git(&external, &["config", "user.name", "T"]);
        run_git(&external, &["commit", "-q", "--allow-empty", "-m", "x"]);
        let linked = repo.join("linked");
        run_git(
            &external,
            &["worktree", "add", "-q", linked.to_str().unwrap()],
        );
        let Err(CoreError::WorkspaceRefused(reason)) = resolve_project(&root, &linked).await else {
            panic!("a worktree with Git data outside the workspace was not refused");
        };
        assert_eq!(reason, "This checkout's Git data is outside the workspace.");
    }

    #[tokio::test]
    async fn fetch_only_shows_incoming_without_moving() {
        let dir = TempDir::new();
        let (workspace, upstream) = cloned(&dir).await;
        let before = head(&workspace.root().unwrap()).await.unwrap();
        upstream_commit(&upstream, "new-file");
        let result = workspace.update(false).await.unwrap();
        assert!(!result.applied);
        assert_eq!(result.incoming.len(), 1);
        assert_eq!(result.incoming[0].subject, "new-file");
        assert_eq!(head(&workspace.root().unwrap()).await.unwrap(), before);
    }

    #[tokio::test]
    async fn update_fast_forwards_audits_and_rolls_back() {
        let dir = TempDir::new();
        let (workspace, upstream) = cloned(&dir).await;
        let root = workspace.root().unwrap();
        let before = head(&root).await.unwrap();
        upstream_commit(&upstream, "new-file");
        let result = workspace.update(true).await.unwrap();
        assert!(result.applied);
        assert!(root.join("new-file").exists());
        let back = workspace.rollback().await.unwrap();
        assert_eq!(back.revision, before);
        assert_eq!(head(&root).await.unwrap(), before);
        assert!(!root.join("new-file").exists());
        assert!(matches!(
            workspace.rollback().await,
            Err(CoreError::Invalid(_))
        ));
        let actions: Vec<String> = workspace
            .store
            .list_audit(None, 10)
            .unwrap()
            .into_iter()
            .map(|row| row.action)
            .collect();
        for action in [
            "workspace.update",
            "workspace.update.result",
            "workspace.rollback",
        ] {
            assert!(actions.iter().any(|row| row == action), "{action}");
        }
    }

    #[tokio::test]
    async fn dirty_library_is_not_updated_and_its_edits_stay() {
        let dir = TempDir::new();
        let (workspace, upstream) = cloned(&dir).await;
        let root = workspace.root().unwrap();
        upstream_commit(&upstream, "new-file");
        std::fs::write(root.join("AGENTS.md"), "local edit").unwrap();
        assert!(matches!(
            workspace.update(true).await,
            Err(CoreError::LibraryDirty(_))
        ));
        assert_eq!(
            std::fs::read_to_string(root.join("AGENTS.md")).unwrap(),
            "local edit"
        );
        assert!(workspace.status(&[]).await.unwrap().library.unwrap().dirty);
    }

    #[tokio::test]
    async fn diverged_library_is_not_a_fast_forward() {
        let dir = TempDir::new();
        let (workspace, upstream) = cloned(&dir).await;
        let root = workspace.root().unwrap();
        run_git(&root, &["config", "user.email", "t@example.com"]);
        run_git(&root, &["config", "user.name", "T"]);
        run_git(&root, &["commit", "-q", "--allow-empty", "-m", "local"]);
        let before = head(&root).await.unwrap();
        upstream_commit(&upstream, "new-file");
        assert!(matches!(
            workspace.update(true).await,
            Err(CoreError::NotFastForward(_))
        ));
        assert_eq!(head(&root).await.unwrap(), before);
    }

    #[tokio::test]
    async fn rollback_refuses_once_the_library_moved_on() {
        let dir = TempDir::new();
        let (workspace, upstream) = cloned(&dir).await;
        let root = workspace.root().unwrap();
        upstream_commit(&upstream, "new-file");
        workspace.update(true).await.unwrap();
        run_git(&root, &["config", "user.email", "t@example.com"]);
        run_git(&root, &["config", "user.name", "T"]);
        run_git(&root, &["commit", "-q", "--allow-empty", "-m", "local"]);
        assert!(matches!(
            workspace.rollback().await,
            Err(CoreError::NotFastForward(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn plain_files_where_links_belong_turn_native_skills_off() {
        let dir = TempDir::new();
        let root = library(&dir.path().join("mine"));
        assert!(native_skills_available(&root));
        let link = root.join(".claude/skills/how");
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, "../../skills/how").unwrap();
        assert!(!native_skills_available(&root));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn library_status_omits_windows_advice_when_links_fail_on_unix() {
        let dir = TempDir::new();
        let root = library(&dir.path().join("mine"));
        let link = root.join(".claude/skills/how");
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, "../../skills/how").unwrap();
        let state = WorkspaceState {
            root,
            adopted: true,
            url: None,
            rollback: None,
            snapshot: None,
        };
        let status = library_status(&state).await;
        assert!(!status.native_skills);
        assert_eq!(
            status.problem.as_deref(),
            Some("Skill links did not materialize, so engines use the MCP skill route.")
        );
        assert!(!status.problem.unwrap().contains("Developer Mode"));
    }

    #[cfg(not(windows))]
    #[test]
    fn fallback_problem_message_omits_windows_advice_on_non_windows() {
        let message = fallback_problem_message();
        assert_eq!(
            message,
            "Skill links did not materialize, so engines use the MCP skill route."
        );
        assert!(!message.contains("On Windows"));
        assert!(!message.contains("Developer Mode"));
    }

    #[tokio::test]
    async fn same_name_target_skills_are_reported_not_touched() {
        let dir = TempDir::new();
        let root = library(&dir.path().join("mine"));
        let target = root.join("repo/app");
        std::fs::create_dir_all(target.join(".claude/skills/how")).unwrap();
        assert_eq!(same_name_skills(&root, &target), [".claude/skills/how"]);
    }

    #[tokio::test]
    async fn a_repeated_status_is_answered_from_the_cache_until_invalidated() {
        let dir = TempDir::new();
        let path = library(&dir.path().join("mine"));
        let workspace = service(&dir).await;
        workspace.setup(adopt(&path)).await.unwrap();
        let clean = workspace.status(&[]).await.unwrap();
        assert!(!clean.library.unwrap().dirty);

        std::fs::write(path.join("scratch.txt"), "x").unwrap();
        let cached = workspace.status(&[]).await.unwrap();
        assert!(!cached.library.unwrap().dirty, "second read hits Git again");

        workspace.invalidate_status();
        assert!(workspace.status(&[]).await.unwrap().library.unwrap().dirty);
    }

    #[tokio::test]
    async fn a_saved_state_skips_the_cache() {
        let dir = TempDir::new();
        let path = library(&dir.path().join("mine"));
        let workspace = service(&dir).await;
        workspace.setup(adopt(&path)).await.unwrap();
        workspace.status(&[]).await.unwrap();
        std::fs::write(path.join("scratch.txt"), "x").unwrap();
        let state = workspace.current().unwrap();
        workspace.save(state).unwrap();
        assert!(workspace.status(&[]).await.unwrap().library.unwrap().dirty);
    }

    #[tokio::test]
    async fn an_expired_status_answers_at_once_and_is_read_again_in_the_background() {
        let dir = TempDir::new();
        let path = library(&dir.path().join("mine"));
        let workspace = service(&dir).await;
        workspace.setup(adopt(&path)).await.unwrap();
        // Nothing kept yet: the call waits for the read.
        let first = workspace.status(&[]).await.unwrap();
        assert!(!first.library.unwrap().dirty);
        std::fs::write(path.join("scratch.txt"), "x").unwrap();
        workspace
            .status_reads
            .age_all(STATUS_FRESH + Duration::from_secs(1));
        let stale = workspace.status(&[]).await.unwrap();
        assert!(!stale.library.unwrap().dirty, "the kept answer is served");
        let mut dirty = false;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            dirty = workspace.status(&[]).await.unwrap().library.unwrap().dirty;
            if dirty {
                break;
            }
        }
        assert!(dirty, "the background read landed");
    }

    #[tokio::test]
    async fn status_git_reads_never_exceed_the_shared_limit() {
        use std::sync::atomic::AtomicUsize;
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let reads = (0..40).map(|_| {
            let (now, most) = (now.clone(), most.clone());
            gated(async move {
                let running = now.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(running, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(5)).await;
                now.fetch_sub(1, Ordering::SeqCst);
            })
        });
        futures_util::future::join_all(reads).await;
        assert!(most.load(Ordering::SeqCst) <= STATUS_GIT_PROCESSES);
        assert!(most.load(Ordering::SeqCst) > 1, "reads still overlap");
    }

    #[test]
    fn skill_link_path_matches_only_host_skill_entries() {
        for valid in [
            ".agents/skills/architect",
            ".claude/skills/how",
            ".junie/skills/tdd",
            ".kiro/skills/plan",
            ".cursor/skills/nested/link",
        ] {
            assert!(is_skill_link_path(valid), "expected valid: {valid}");
        }
        for invalid in [
            "",
            "AGENTS.md",
            "skills/how",
            ".agents/skills",
            ".agents/skills/",
            ".agents/other/how",
            ".git/skills/how",
            "./skills/how",
            "../skills/how",
            ".agents/skills/..",
            ".agents/skills/../how",
            ".agents/skills/.",
            ".agents/skills//how",
        ] {
            assert!(!is_skill_link_path(invalid), "expected invalid: {invalid}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fresh_clone_persists_core_symlinks_true() {
        let dir = TempDir::new();
        let (workspace, _) = cloned(&dir).await;
        let root = workspace.root().unwrap();
        let configured = text(
            &git(&root, &["config", "--local", "--get", "core.symlinks"])
                .await
                .unwrap(),
        );
        assert_eq!(configured, "true");
        assert!(native_skills_available(&root));
    }

    #[cfg(unix)]
    fn library_with_four_hosts(root: &Path) -> PathBuf {
        let root = library(root);
        for host in [".junie", ".kiro"] {
            let links = root.join(host).join("skills");
            std::fs::create_dir_all(&links).unwrap();
            std::os::unix::fs::symlink("../../skills/how", links.join("how")).unwrap();
        }
        run_git(&root, &["add", "."]);
        run_git(&root, &["commit", "-q", "-m", "extra host skill links"]);
        root
    }

    #[cfg(unix)]
    async fn cloned_four_hosts(dir: &TempDir) -> (Arc<Workspace>, PathBuf) {
        let upstream = library_with_four_hosts(&dir.path().join("upstream"));
        let workspace = service(dir).await;
        workspace
            .setup(WorkspaceSetup {
                url: Some(upstream.to_string_lossy().into_owned()),
                adopt_path: None,
            })
            .await
            .unwrap();
        (workspace, upstream)
    }

    #[cfg(unix)]
    fn remove_host_skill_links(root: &Path) {
        for host in [".agents", ".claude", ".junie", ".kiro"] {
            std::fs::remove_file(root.join(host).join("skills/how")).unwrap();
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn deleted_tracked_skill_symlinks_self_heal_across_status_identity_and_update() {
        let dir = TempDir::new();
        let (workspace, upstream) = cloned_four_hosts(&dir).await;
        let root = workspace.root().unwrap();

        // 1. status() self-heals deleted tracked skill symlinks.
        remove_host_skill_links(&root);
        assert!(!native_skills_available(&root));
        workspace.invalidate_status();
        let status = workspace.status(&[]).await.unwrap().library.unwrap();
        assert!(status.native_skills);
        assert!(!status.dirty, "{:?}", status.dirty_files);
        assert!(status.problem.is_none(), "{:?}", status.problem);

        // 2. identity() self-heals deleted tracked skill symlinks.
        remove_host_skill_links(&root);
        let (_, dirty) = workspace.identity().await.unwrap();
        assert!(!dirty);
        assert!(native_skills_available(&root));

        // 3. update(true) self-heals deleted tracked skill symlinks and fast-forwards.
        upstream_commit(&upstream, "incoming.txt");
        remove_host_skill_links(&root);
        let result = workspace.update(true).await.unwrap();
        assert!(result.applied);
        assert!(root.join("incoming.txt").is_file());
        assert!(native_skills_available(&root));
        assert!(dirty_files(&root).await.unwrap().is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn skill_link_repair_preserves_real_user_edits_and_refuses_update() {
        let dir = TempDir::new();
        let upstream = library_with_four_hosts(&dir.path().join("upstream"));
        // Add a tracked regular file (mode 100644) under .agents/skills/ to verify
        // only tracked 120000 symlinks are ever restored, and a tracked file sorting
        // before `.agents/` so we can test staged renames (`R `) in porcelain `-z`.
        std::fs::write(upstream.join(".agents/skills/README.md"), "keep deleted\n").unwrap();
        std::fs::write(upstream.join(".a-rename-src"), "rename me\n").unwrap();
        run_git(&upstream, &["add", "."]);
        run_git(&upstream, &["commit", "-q", "-m", "regular files"]);

        let workspace = service(&dir).await;
        workspace
            .setup(WorkspaceSetup {
                url: Some(upstream.to_string_lossy().into_owned()),
                adopt_path: None,
            })
            .await
            .unwrap();
        let root = workspace.root().unwrap();
        upstream_commit(&upstream, "incoming.txt");

        // Staged rename (`R `) emits a second NUL-terminated path before `.agents/...`;
        // the parser must consume it without desyncing subsequent `" D"` entries.
        run_git(&root, &["mv", ".a-rename-src", ".a-rename-dst"]);
        // Unstaged deletions of tracked 120000 symlinks.
        for host in [".agents", ".junie"] {
            std::fs::remove_file(root.join(host).join("skills/how")).unwrap();
        }
        // Tracked skill symlink replaced by a plain file (` T` typechange, as on
        // Windows without Developer Mode) must NOT be overwritten.
        let typechange = root.join(".kiro/skills/how");
        std::fs::remove_file(&typechange).unwrap();
        std::fs::write(&typechange, "../../skills/how").unwrap();
        // Staged deletion of a symlink (status "D ") must NOT be undone.
        run_git(&root, &["rm", "-q", "--cached", ".claude/skills/how"]);
        std::fs::remove_file(root.join(".claude/skills/how")).unwrap();
        // Deleted tracked non-symlink (mode 100644) must NOT be restored.
        std::fs::remove_file(root.join(".agents/skills/README.md")).unwrap();
        // Modified tracked file and untracked file must stay intact.
        std::fs::write(root.join("AGENTS.md"), "my real edit\n").unwrap();
        std::fs::write(root.join("notes.txt"), "untracked note\n").unwrap();

        assert!(matches!(
            workspace.update(true).await,
            Err(CoreError::LibraryDirty(_))
        ));

        // Unstaged 120000 symlinks after the staged rename were restored.
        for host in [".agents", ".junie"] {
            assert!(
                std::fs::symlink_metadata(root.join(host).join("skills/how"))
                    .is_ok_and(|meta| meta.file_type().is_symlink()),
                "{host}/skills/how should be restored"
            );
        }
        // Typechanged plain file (` T`) was preserved untouched.
        assert!(
            std::fs::symlink_metadata(&typechange).is_ok_and(|meta| meta.file_type().is_file()),
            ".kiro/skills/how typechange must remain a plain file"
        );
        assert_eq!(
            std::fs::read_to_string(&typechange).unwrap(),
            "../../skills/how"
        );
        // Staged rename, real user edits, and non-symlink / staged deletions were preserved.
        assert_eq!(
            std::fs::read_to_string(root.join(".a-rename-dst")).unwrap(),
            "rename me\n"
        );
        assert!(!root.join(".a-rename-src").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("AGENTS.md")).unwrap(),
            "my real edit\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("notes.txt")).unwrap(),
            "untracked note\n"
        );
        assert!(!root.join(".claude/skills/how").exists());
        assert!(!root.join(".agents/skills/README.md").exists());
        assert!(workspace.identity().await.unwrap().1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn adopted_workspace_is_never_auto_repaired() {
        let dir = TempDir::new();
        let path = library(&dir.path().join("mine"));
        let workspace = service(&dir).await;
        workspace.setup(adopt(&path)).await.unwrap();

        let link = path.join(".claude/skills/how");
        std::fs::remove_file(&link).unwrap();
        workspace.invalidate_status();

        let status = workspace.status(&[]).await.unwrap().library.unwrap();
        assert!(status.adopted);
        assert!(status.dirty);
        assert!(!status.native_skills);
        assert!(
            std::fs::symlink_metadata(&link).is_err(),
            "adopted workspace must never be modified"
        );
        assert!(workspace.identity().await.unwrap().1);
        assert!(std::fs::symlink_metadata(&link).is_err());
    }
}
