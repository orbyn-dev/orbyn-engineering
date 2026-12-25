use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use orbyn_contracts::{IncomingCommit, LibraryUpdateResult, WorkspaceSetup, WorkspaceStatus};
use serde_json::json;

use super::boundary::{
    dirty_files, head, remove_path_no_follow, repair_missing_skill_links, validate_library,
};
use super::status::{ahead_behind, incoming, revision_of, upstream_of};
use super::{
    CLONE_SYMLINKS, RemovalFence, Rollback, Workspace, WorkspaceState, migrate_library_url,
};
use crate::error::{CoreError, Result};
use crate::source_control::git::{git, text};
use crate::util::{canonicalize, new_id};

impl Workspace {
    /// Nothing needs this: the library is always there. Adopting uses a checkout the
    /// person chose, leaving it where it is apart from its ignored `repo/`, and can be
    /// done at any time no run is active. A URL, or nothing, asks for the clone now
    /// rather than whenever the background attempt next gets to it.
    pub async fn setup(&self, request: WorkspaceSetup) -> Result<WorkspaceStatus> {
        let WorkspaceSetup { url, adopt_path } = request;
        if url.is_some() && adopt_path.is_some() {
            return Err(CoreError::Invalid(
                "Choose a URL or a folder, not both.".into(),
            ));
        }
        if let Some(path) = adopt_path {
            return self.adopt(Path::new(&path)).await;
        }
        let migrate = |u: String| migrate_library_url(&u).unwrap_or(u);
        let url = url.map(migrate);
        let upgraded = {
            let _upgrading = self.upgrading.lock().await;
            match self.current() {
                Some(mut s) if s.snapshot.is_some() => {
                    s.url = url.or_else(|| s.url.map(migrate));
                    self.save(s)?;
                    true
                }
                Some(_) if url.is_none() => false,
                Some(_) => {
                    let msg = "The library is already a clone. Adopt a folder to use another.";
                    return Err(CoreError::Invalid(msg.into()));
                }
                None => {
                    let u = url.unwrap_or_else(|| migrate(self.default_url.clone()));
                    let state = self.clone_library(&u).await?;
                    self.install_state_locked(state).await?;
                    false
                }
            }
        };
        if upgraded {
            self.upgrade_snapshot(false).await?;
        }
        self.compute_status(&[]).await
    }

    async fn adopt(&self, path: &Path) -> Result<WorkspaceStatus> {
        let state = WorkspaceState {
            root: validate_library(path).await?,
            adopted: true,
            url: None,
            rollback: None,
            snapshot: None,
        };
        let _upgrading = self.upgrading.lock().await;
        self.install_state_locked(state).await?;
        drop(_upgrading);
        self.compute_status(&[]).await
    }

    async fn install_state_locked(&self, state: WorkspaceState) -> Result<()> {
        let _library = self.library_access.write().await;
        if state.adopted && !self.store.active_runs()?.is_empty() {
            return Err(CoreError::RunsActive);
        }
        std::fs::create_dir_all(state.root.join("repo"))?;
        // Recheck: a concurrent writer could have changed the boundary.
        validate_library(&state.root).await?;
        self.audit(
            "workspace.setup",
            &state.root.to_string_lossy(),
            json!({ "adopted": state.adopted, "url": state.url }),
        )?;
        // Another library replaces the one any overlay revision was validated from.
        self.clear_skill_library_overlay()?;
        self.save(state)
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
        self.clear_skill_library_overlay()?;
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

    /// Check the current binding under the same lock that installs a checkout
    /// fence. A library update can defer dispatch without blocking queue edits.
    pub(crate) fn with_thread_checkout<T>(
        &self,
        id: &str,
        change: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let _moving = self.moving_lock();
        self.check_not_removing(Path::new(&self.store.thread(id)?.cwd))?;
        change()
    }

    /// Refuses admission under a checkout being removed or restored.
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
                "This worktree is being removed or restored. Try again in a moment.".into(),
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

    pub(super) fn moving_lock(&self) -> std::sync::MutexGuard<'_, bool> {
        self.moving
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Takes the library for a move: refuses local edits and any active run.
    async fn begin_move(&self, state: &WorkspaceState) -> Result<MoveGuard<'_>> {
        let _repairing = self.repairing.lock().await;
        self.check_clean_locked(state).await?;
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

    async fn check_clean_locked(&self, state: &WorkspaceState) -> Result<()> {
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
        Ok(())
    }

    /// Fetches only: the merge is a separate, explicit step.
    pub async fn fetch(&self) -> Result<Vec<IncomingCommit>> {
        let _reader = self.library_access.read().await;
        self.fetch_unlocked().await
    }

    // The caller already holds library_access. Reacquiring a read lock could wait
    // behind a queued writer while that writer waits for the caller's first lock.
    pub(super) async fn fetch_unlocked(&self) -> Result<Vec<IncomingCommit>> {
        let root = self.root()?;
        if upstream_of(&root).await.is_none() {
            self.wake_upgrade();
            return Ok(Vec::new());
        }
        git(&root, &["fetch", "--no-recurse-submodules"]).await?;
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
        let target = text(&git(&root, &["rev-parse", "--verify", "@{upstream}"]).await?)
            .trim()
            .to_owned();
        let (ahead, _) = ahead_behind(&root).await?;
        if ahead > 0 {
            return Err(CoreError::NotFastForward(
                "The library has its own commits, so it cannot fast-forward.".into(),
            ));
        }
        // Hold the admission and move fence from before the checkpoint through the
        // merge, so no run can pin a generation the failed move later rewinds and two
        // updates cannot publish over each other.
        let _guard = self.begin_move(&state).await?;
        let checkpoint = self.skill_library.checkpoint();
        #[cfg(test)]
        if self.hold_update_publish.swap(false, Ordering::SeqCst) {
            self.update_publish_started.notify_one();
            self.update_publish_release.notified().await;
        }
        // Validate and publish the fetched commit before moving the live root.
        self.publish_skill_library_git(&root, &target, Some(&revision))
            .await?;
        if let Err(e) = self.audit(
            "workspace.update",
            &root.to_string_lossy(),
            json!({ "from": revision, "incoming": pending.len() }),
        ) {
            let r = self.skill_library.restore_overlay(checkpoint);
            return Err(self.restore_overlay_or_clear(r, "Update audit failed", e));
        }
        let merge_args: &[&str] = if cfg!(unix) && !state.adopted {
            &[
                "-c",
                CLONE_SYMLINKS,
                "merge",
                "--ff-only",
                "--quiet",
                &target,
            ]
        } else {
            &["merge", "--ff-only", "--quiet", &target]
        };
        #[cfg(test)]
        let merged = if self.fail_next_update_merge.swap(false, Ordering::SeqCst) {
            Err(CoreError::Git("injected update merge failure".into()))
        } else {
            git(&root, merge_args).await
        };
        #[cfg(not(test))]
        let merged = git(&root, merge_args).await;
        if let Err(error) = merged {
            let prior = checkpoint
                .current
                .as_ref()
                .is_none_or(|c| c.revision == revision);
            if let Some(early) = self
                .check_failed_update_merge(&root, &revision, &target, prior, &error)
                .await
            {
                return Err(early);
            }
            let r = self.skill_library.restore_overlay(checkpoint);
            return Err(self.restore_overlay_or_clear(r, "The update merge failed", error));
        }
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
        // Validate and publish the target before moving the root. A publication failure
        // leaves the root, current pointer and rollback state exactly as they were, so
        // the rollback can be retried and nothing silently disagrees.
        let checkpoint = self.skill_library.checkpoint();
        self.publish_skill_library_git(&root, &rollback.from, Some(&revision))
            .await?;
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
        #[cfg(test)]
        let injected = self.fail_next_rollback_reset.swap(false, Ordering::SeqCst);
        #[cfg(test)]
        let reset = if injected {
            Err(CoreError::Git("injected rollback reset failure".into()))
        } else {
            git(&root, reset_args).await
        };
        #[cfg(not(test))]
        let reset = git(&root, reset_args).await;
        let mut state = state;
        if let Err(error) = reset {
            let actual = head(&root).await.unwrap_or_default();
            if actual == rollback.from {
                // The reset reported an error yet the root reached the target and the
                // overlay already publishes it; both agree. Clear the rollback state and
                // report honestly so nobody assumes the worktree is clean.
                state.rollback = None;
                self.save(state)?;
                return Err(CoreError::Invalid(format!(
                    "The library is at {}, but the rollback reset reported an error; check local files before continuing. ({error})",
                    rollback.from
                )));
            }
            let prior_matches_root = checkpoint
                .current
                .as_ref()
                .is_none_or(|current| current.revision == rollback.to);
            if actual == rollback.to && prior_matches_root {
                match self.skill_library.restore_overlay(checkpoint) {
                    Ok(()) => return Err(error),
                    Err(restore_error) => {
                        let _ = self.clear_skill_library_overlay();
                        return Err(CoreError::Invalid(format!(
                            "The rollback reset failed and the previous overlay could not be restored; the overlay was cleared so the workspace root is read. Root: {actual}. Reset error: {error}. Restore error: {restore_error}."
                        )));
                    }
                }
            }
            // The root is not where the prior overlay points, or the prior overlay did
            // not match it. Fall back to the root so both agree and report honestly. Keep
            // rollback state only when the root is still at the pre-rollback commit.
            let _ = self.clear_skill_library_overlay();
            if actual != rollback.to {
                state.rollback = None;
                self.save(state)?;
            }
            return Err(CoreError::Invalid(format!(
                "The rollback reset failed and the overlay was cleared so the workspace root is read. The root is at {actual}; check local files before continuing. ({error})"
            )));
        }
        state.rollback = None;
        self.save(state)?;
        Ok(LibraryUpdateResult {
            applied: true,
            previous_revision: Some(revision),
            revision: rollback.from,
            incoming: Vec::new(),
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
