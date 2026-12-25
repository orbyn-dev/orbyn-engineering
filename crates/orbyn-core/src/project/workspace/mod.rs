//! The one managed workspace: a library checkout whose ignored `repo/` holds every
//! target. Boundary checks use Git metadata only; nothing here runs project code,
//! and no file is ever written into a target. Library updates are fast-forward only
//! and happen only when asked for.

mod boundary;
mod ops;
mod provision;
mod skills_overlay;
mod status;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::store::{AuditRecord, Store};

pub(crate) use boundary::remove_path_no_follow;
use boundary::repair_missing_skill_links;
pub use boundary::{
    ProjectRoot, check_target, guard_library, native_skills_available, real_path, resolve_project,
    validate_library,
};
use status::{STATUS_FRESH, STATUS_MAX_AGE, upstream_of};

pub const DEFAULT_LIBRARY_URL: &str = "https://github.com/orbyn-dev/orbyn-fullstack-skills";
/// The library's old GitHub path, still saved by older installs and their remotes.
const LEGACY_LIBRARY_REPOSITORY: &str = "kinqsradio/orbyn-fullstack-skills";
const LIBRARY_REPOSITORY: &str = "orbyn-dev/orbyn-fullstack-skills";
pub(super) const STATE_KEY: &str = "workspace";
pub(super) const INSTRUCTIONS: &[&str] = &[
    "AGENTS.md",
    "AGENT.md",
    "CLAUDE.md",
    ".cursorrules",
    "codex.md",
    "CONTRIBUTING.md",
    "SECURITY.md",
];
pub(super) const HOSTS: &[&str] = &[".agents", ".claude", ".cursor"];
/// Skill link directories that must materialize for native discovery.
pub(super) const LINK_ROOTS: &[&str] = &[".claude/skills", ".agents/skills"];
pub(super) const CLONE_SYMLINKS: &str = "core.symlinks=true";
/// Maximum path arguments per Git invocation when verifying or restoring skill links,
/// staying well below Windows command-line length limits.
pub(super) const REPAIR_CHUNK_SIZE: usize = 64;

/// Rewrites a URL that still names the library's old GitHub path.
pub(super) fn migrate_library_url(url: &str) -> Option<String> {
    let (before, after) = url.split_once(LEGACY_LIBRARY_REPOSITORY)?;
    Some(format!("{before}{LIBRARY_REPOSITORY}{after}"))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Rollback {
    pub(super) from: String,
    pub(super) to: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct WorkspaceState {
    pub(super) root: PathBuf,
    pub(super) adopted: bool,
    pub(super) url: Option<String>,
    pub(super) rollback: Option<Rollback>,
    /// The revision of the snapshot this still is, until a clone replaces it.
    #[serde(default)]
    pub(super) snapshot: Option<String>,
}

pub struct Workspace {
    pub(super) store: Arc<Store>,
    pub(super) data_dir: PathBuf,
    /// Validated skill-library revisions shared with `SkillService`; workspace updates,
    /// upgrades and rollbacks publish through it before the live root moves.
    pub(super) skill_library: Arc<crate::tools::skills_refresh::SkillLibraryStore>,
    pub(super) default_url: String,
    /// The folder of the library snapshot that ships with the app.
    pub(super) bundle: Option<PathBuf>,
    /// One replacement at a time, whoever started it.
    pub(super) upgrading: tokio::sync::Mutex<()>,
    /// Serializes self-healing of missing tracked skill symlinks and library moves
    /// so concurrent reads and moves never race on `.git/index.lock` or `.git/config.lock`.
    pub(super) repairing: tokio::sync::Mutex<()>,
    /// A replacement waits for library readers and their child processes to finish.
    pub(super) library_access: tokio::sync::RwLock<()>,
    #[cfg(test)]
    pub(super) replacement_ready: tokio::sync::Notify,
    #[cfg(test)]
    pub(super) fail_next_rollback_reset: AtomicBool,
    #[cfg(test)]
    pub(super) fail_next_update_merge: AtomicBool,
    #[cfg(test)]
    pub(super) hold_update_publish: AtomicBool,
    #[cfg(test)]
    pub(super) update_publish_started: tokio::sync::Notify,
    #[cfg(test)]
    pub(super) update_publish_release: tokio::sync::Notify,
    pub(super) upgrade_wake: tokio::sync::Notify,
    pub(super) idle_poll: std::time::Duration,
    pub(super) state: RwLock<Option<WorkspaceState>>,
    /// True while the library is moving. Admission takes this lock too, so a run
    /// and an update can never slip past each other's check.
    pub(super) moving: Mutex<bool>,
    /// Worktree folders a cleanup pass is about to remove. Admission refuses a run in one.
    pub(super) removing: Mutex<Vec<PathBuf>>,
    /// Set from an app install until exit, or until the install fails.
    pub(super) installing: AtomicBool,
    /// The last computed status per set of projects; dropped when the library or its
    /// position changes. An invalidation also keeps a slow read that began before it
    /// from storing.
    pub(super) status_reads: crate::util::swr::Swr<orbyn_contracts::WorkspaceStatus>,
    /// Counts the changes to the library itself (setup, a fetch, an update, a rollback),
    /// for what shows its state, such as the update status.
    pub(super) library_changes: tokio::sync::watch::Sender<u64>,
    /// Why the last snapshot upgrade attempt failed, cleared by a successful retry.
    pub(super) snapshot_error: Mutex<Option<String>>,
}

pub(super) fn refused(message: impl Into<String>) -> CoreError {
    CoreError::WorkspaceRefused(message.into())
}

impl Workspace {
    pub fn new(
        store: Arc<Store>,
        data_dir: PathBuf,
        default_url: String,
        bundle: Option<PathBuf>,
    ) -> Result<Self> {
        let default_url = migrate_library_url(&default_url).unwrap_or(default_url);
        let state = match store.setting(STATE_KEY)? {
            Some(text) => Some(serde_json::from_str(&text).map_err(|error| {
                tracing::warn!(%error, "corrupt persisted workspace state in settings");
                CoreError::StoredDataDamaged("workspace state is corrupted".into())
            })?),
            None => None,
        };
        let skill_library = Arc::new(crate::tools::skills_refresh::SkillLibraryStore::open(
            &data_dir,
        ));
        Ok(Self {
            store,
            data_dir,
            skill_library,
            default_url,
            bundle,
            upgrading: tokio::sync::Mutex::new(()),
            repairing: tokio::sync::Mutex::new(()),
            library_access: tokio::sync::RwLock::new(()),
            #[cfg(test)]
            replacement_ready: tokio::sync::Notify::new(),
            #[cfg(test)]
            fail_next_rollback_reset: AtomicBool::new(false),
            #[cfg(test)]
            fail_next_update_merge: AtomicBool::new(false),
            #[cfg(test)]
            hold_update_publish: AtomicBool::new(false),
            #[cfg(test)]
            update_publish_started: tokio::sync::Notify::new(),
            #[cfg(test)]
            update_publish_release: tokio::sync::Notify::new(),
            upgrade_wake: tokio::sync::Notify::new(),
            idle_poll: provision::IDLE_POLL,
            state: RwLock::new(state),
            moving: Mutex::new(false),
            removing: Mutex::new(Vec::new()),
            installing: AtomicBool::new(false),
            status_reads: crate::util::swr::Swr::new(STATUS_FRESH, STATUS_MAX_AGE, 8),
            library_changes: tokio::sync::watch::channel(0).0,
            snapshot_error: Mutex::new(None),
        })
    }

    pub(super) async fn repair_managed_skill_links(&self, state: &WorkspaceState) -> Result<usize> {
        if state.adopted {
            return Ok(0);
        }
        let _guard = self.repairing.lock().await;
        repair_missing_skill_links(&state.root).await
    }

    pub(super) fn current(&self) -> Option<WorkspaceState> {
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
    pub(super) fn library_changed(&self) {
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

    /// The last failed snapshot upgrade, shown in Settings until an upgrade succeeds.
    pub(super) fn snapshot_error(&self) -> Option<String> {
        self.snapshot_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(super) fn record_snapshot_error(&self, error: Option<String>) {
        let changed = {
            let mut slot = self
                .snapshot_error
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let changed = *slot != error;
            *slot = error;
            changed
        };
        if changed {
            self.library_changed();
        }
    }

    pub fn set_notify(&self, notify: &crate::util::swr::Notify) {
        self.status_reads.set_notify(notify.clone());
    }

    pub(super) fn save(&self, state: WorkspaceState) -> Result<()> {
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

    pub(super) fn audit(&self, action: &str, target: &str, detail: Value) -> Result<()> {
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
}

/// Keeps a worktree folder closed to new runs. See [`Workspace::fence_removal`].
pub struct RemovalFence<'a> {
    pub(super) workspace: &'a Workspace,
    pub(super) root: PathBuf,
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
mod state_error_tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn workspace_new_fails_closed_on_corrupt_persisted_state() {
        let dir = TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "e").unwrap());
        store.set_setting(STATE_KEY, "{not valid json").unwrap();
        let err = match Workspace::new(
            store,
            dir.path().to_path_buf(),
            "https://example.com".into(),
            None,
        ) {
            Ok(_) => panic!("expected corrupt workspace state to return Err"),
            Err(err) => err,
        };
        assert!(matches!(err, CoreError::StoredDataDamaged(_)), "{err:?}");
    }
}
