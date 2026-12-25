//! The library is part of the product, so nobody sets it up. First launch unpacks the
//! snapshot the app ships with, which needs no network and takes no time to speak of.
//! Later, when Git and a network are there, a real clone replaces it so updates can
//! arrive, and until that works the snapshot simply stays. Neither step touches a
//! target, and neither makes a run wait.

mod archive;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::status::revision_of;
use super::{
    CLONE_SYMLINKS, Workspace, WorkspaceState, migrate_library_url, upstream_of, validate_library,
};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git::{git, text};
use crate::tools::skills_refresh::validate_library_tree;
use crate::util::{canonicalize, new_id};

use archive::{
    CLONE_TIMEOUT, FIRST_ATTEMPT, LIBRARY_DIR, LONGEST_GAP, REPLACED, SET_ASIDE, STAGING, Staging,
    UNKNOWN, clear_staging, commit_snapshot, read_bundle, recover_replacement, settle_replaced,
    trace_phase, unpack, write_empty_library,
};
pub(super) use archive::{UNBUNDLED, idle_poll};

impl Workspace {
    /// Runs fast recovery and returns `true` when the managed library markers exist on disk.
    pub fn prepare_warm(&self) -> Result<bool> {
        let Some(state) = self.current() else {
            return Ok(false);
        };
        std::fs::create_dir_all(&self.data_dir)?;
        let data = canonicalize(&self.data_dir)?;
        recover_replacement(&data)?;
        clear_staging(&data)?;
        Ok(!state.adopted
            && state.root.join("skills/catalog.json").is_file()
            && state.root.join("AGENTS.md").is_file())
    }

    /// Runs slow warm-startup checks under `upgrading` and aborts saving if `current()` mutated.
    pub async fn settle_warm(&self) -> Result<()> {
        let _one_at_a_time = self.upgrading.lock().await;
        match self.current() {
            Some(state) if !state.adopted && state.root.exists() => self.settle_state(state).await,
            _ => Ok(()),
        }
    }

    /// Makes sure there is a library before the service answers anything. A library
    /// already in place is left exactly as it is, and an adopted one is never looked
    /// at, even when it has gone missing: that folder is the person's.
    pub async fn provision(&self) -> Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        let data = canonicalize(&self.data_dir)?;
        recover_replacement(&data)?;
        clear_staging(&data)?;
        let root = data.join(LIBRARY_DIR);
        let mut url =
            migrate_library_url(&self.default_url).unwrap_or_else(|| self.default_url.clone());
        match self.current() {
            Some(state) if state.adopted => return Ok(()),
            Some(state) if state.root.exists() => return self.settle_state(state).await,
            // Saved, then a crash before the folder arrived, or a person removed it.
            Some(state) => {
                let saved = state.url.unwrap_or_else(|| url.clone());
                url = migrate_library_url(&saved).unwrap_or(saved);
            }
            None if root.exists() => match validate_library(&root).await {
                Ok(real) => return self.keep_found_library(real).await,
                Err(error) => {
                    tracing::warn!("set aside an unusable library: {error}");
                    let aside = data.join(format!("{SET_ASIDE}{}", new_id()));
                    std::fs::rename(&root, aside)?;
                }
            },
            None => {}
        }
        self.install_snapshot(&data, &root, url).await
    }

    /// A crash can land between a replacement and saving it.
    async fn settle_state(&self, mut state: WorkspaceState) -> Result<()> {
        let snapshot = state.clone();
        let mut changed = false;
        if let Some(url) = state.url.as_deref().and_then(migrate_library_url) {
            state.url = Some(url);
            changed = true;
        }
        if !state.adopted
            && let Some(url) = self.migrate_remote_origin(&state.root).await
            && state.url.is_none()
        {
            state.url = Some(url);
            changed = true;
        }
        if state.snapshot.is_some() && upstream_of(&state.root).await.is_some() {
            state.snapshot = None;
            changed = true;
        }
        let key = |s: &WorkspaceState| {
            (
                s.root.clone(),
                s.adopted,
                s.url.clone(),
                s.snapshot.clone(),
                s.rollback.as_ref().map(|r| (r.from.clone(), r.to.clone())),
            )
        };
        if !self.current().is_some_and(|c| key(&c) == key(&snapshot)) {
            return Ok(());
        }
        if changed {
            self.save(state.clone())?;
        }
        if let Err(error) = self.repair_managed_skill_links(&state).await {
            tracing::warn!(
                root = %state.root.display(),
                error = %error,
                "could not repair missing skill symlinks during workspace startup"
            );
        }
        Ok(())
    }

    /// Points a managed library's `origin` at the new GitHub path when it still names the old one.
    async fn migrate_remote_origin(&self, root: &Path) -> Option<String> {
        let origin = git(root, &["remote", "get-url", "origin"]).await.ok()?;
        let current = text(&origin);
        let migrated = migrate_library_url(&current)?;
        if let Err(error) = git(root, &["remote", "set-url", "origin", &migrated]).await {
            tracing::warn!(
                root = %root.display(),
                error = %error,
                "could not migrate the legacy library remote"
            );
            return None;
        }
        Some(migrated)
    }

    async fn keep_found_library(&self, root: PathBuf) -> Result<()> {
        let tracked = upstream_of(&root).await.is_some();
        let origin = git(&root, &["remote", "get-url", "origin"]).await;
        let fallback =
            migrate_library_url(&self.default_url).unwrap_or_else(|| self.default_url.clone());
        let url = match origin {
            Ok(bytes) => {
                let current = text(&bytes);
                match migrate_library_url(&current) {
                    Some(migrated) => {
                        if let Err(error) =
                            git(&root, &["remote", "set-url", "origin", &migrated]).await
                        {
                            tracing::warn!(
                                root = %root.display(),
                                error = %error,
                                "could not migrate the legacy library remote"
                            );
                        }
                        migrated
                    }
                    None => current,
                }
            }
            Err(_) => fallback,
        };
        self.clear_skill_library_overlay()?;
        self.save(WorkspaceState {
            root,
            adopted: false,
            url: Some(url),
            rollback: None,
            snapshot: (!tracked).then(|| UNKNOWN.to_owned()),
        })
    }

    async fn install_snapshot(&self, data: &Path, root: &Path, url: String) -> Result<()> {
        let staging = Staging(data.join(format!("{STAGING}{}", new_id())));
        trace_phase("snapshot.staging", "begin");
        std::fs::create_dir_all(&staging.0)?;
        trace_phase("snapshot.staging", "end");
        let bundle = self.bundle.as_deref().and_then(read_bundle);
        let revision = match bundle {
            Some((archive, revision)) => {
                trace_phase("snapshot.unpack", "begin");
                unpack(&archive, &staging.0)?;
                trace_phase("snapshot.unpack", "end");
                revision
            }
            None => {
                trace_phase("snapshot.empty", "begin");
                write_empty_library(&staging.0)?;
                trace_phase("snapshot.empty", "end");
                UNBUNDLED.to_owned()
            }
        };
        trace_phase("snapshot.validate", "begin");
        validate_library_tree(&staging.0)?;
        trace_phase("snapshot.validate", "end");
        commit_snapshot(&staging.0, &revision).await;
        trace_phase("snapshot.repo", "begin");
        std::fs::create_dir_all(staging.0.join("repo"))?;
        trace_phase("snapshot.repo", "end");
        // State first: a crash here reads as a library that went missing, and a
        // finished folder never exists with nothing saying what it is.
        trace_phase("snapshot.state", "begin");
        self.clear_skill_library_overlay()?;
        self.save(WorkspaceState {
            root: root.to_path_buf(),
            adopted: false,
            url: Some(url),
            rollback: None,
            snapshot: Some(revision),
        })?;
        trace_phase("snapshot.state", "end");
        trace_phase("snapshot.rename", "begin");
        std::fs::rename(&staging.0, root)?;
        trace_phase("snapshot.rename", "end");
        Ok(())
    }

    /// Refuses to replace anything a person changed. `repo/` crosses over, so it is the
    /// one thing allowed; anything else ignored would be lost with the old folder.
    async fn check_replaceable(&self, state: &WorkspaceState) -> Result<()> {
        let root = &state.root;
        if !root.join(".git").exists() {
            return Ok(());
        }
        let is_dirty = |bytes: &[u8]| {
            String::from_utf8_lossy(bytes)
                .lines()
                .any(|line| !is_disposable_status_line(line))
        };
        let status = git(root, &["status", "--porcelain", "--ignored"]).await?;
        if is_dirty(&status) {
            if !state.adopted {
                match self.repair_managed_skill_links(state).await {
                    Ok(restored) if restored > 0 => {
                        let rechecked = git(root, &["status", "--porcelain", "--ignored"]).await?;
                        if !is_dirty(&rechecked) {
                            return Ok(());
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        tracing::warn!(
                            root = %root.display(),
                            error = %error,
                            "could not repair missing skill symlinks before replacing snapshot"
                        );
                    }
                }
            }
            return Err(CoreError::LibraryDirty(
                "The library has local edits, so it stays as it is.".into(),
            ));
        }
        Ok(())
    }

    /// Replaces a snapshot with a clone of its URL. `Ok(false)` means there was nothing
    /// to do. Any failure leaves the snapshot in place; with `wait`, a finished clone
    /// waits for a moment with no run, and without it a run is `RunsActive`.
    pub async fn upgrade_snapshot(&self, wait: bool) -> Result<bool> {
        let result = self.upgrade_snapshot_inner(wait).await;
        self.record_snapshot_error(result.as_ref().err().map(|e| e.public_message()));
        result
    }

    async fn upgrade_snapshot_inner(&self, wait: bool) -> Result<bool> {
        let _one_at_a_time = self.upgrading.lock().await;
        let Some(mut state) = self.current() else {
            return Ok(false);
        };
        if state.adopted || state.snapshot.is_none() {
            return Ok(false);
        }
        let saved = state
            .url
            .clone()
            .unwrap_or_else(|| self.default_url.clone());
        let url = match migrate_library_url(&saved) {
            Some(migrated) => {
                state.url = Some(migrated.clone());
                self.save(state.clone())?;
                migrated
            }
            None => saved,
        };
        if url.starts_with('-') {
            return Err(CoreError::Invalid("That URL is not valid.".into()));
        }
        self.check_replaceable(&state).await?;
        let data = canonicalize(&self.data_dir)?;
        let staging = Staging(data.join(format!("{STAGING}{}", new_id())));
        let target = staging.0.to_string_lossy().into_owned();
        let args = if cfg!(unix) {
            [
                "clone",
                "-c",
                CLONE_SYMLINKS,
                "--quiet",
                "--",
                &url,
                &target,
            ]
        } else {
            [
                "-c",
                CLONE_SYMLINKS,
                "clone",
                "--quiet",
                "--",
                &url,
                &target,
            ]
        };
        match tokio::time::timeout(CLONE_TIMEOUT, git(&data, &args)).await {
            Ok(cloned) => cloned?,
            Err(_) => return Err(CoreError::Git("The clone took too long.".into())),
        };
        validate_library(&staging.0).await?;
        validate_library_tree(&staging.0)?;
        let commit = text(&git(&staging.0, &["rev-parse", "HEAD"]).await?)
            .trim()
            .to_owned();
        let previous = revision_of(&state).await?;
        loop {
            #[cfg(test)]
            self.replacement_ready.notify_one();
            let writer = self.library_access.write().await;
            if !self
                .current()
                .is_some_and(|c| !c.adopted && c.snapshot == state.snapshot && c.root == state.root)
            {
                return Ok(false);
            }
            self.check_replaceable(&state).await?;
            let moving = match self.claim_moving() {
                Ok(guard) => guard,
                Err(CoreError::RunsActive) if wait => {
                    drop(writer);
                    tokio::time::sleep(self.idle_poll).await;
                    continue;
                }
                Err(error) => return Err(error),
            };
            let checkpoint = self.skill_library.checkpoint();
            let prev = Some(previous.as_str());
            self.publish_skill_library_staging(&staging.0, &commit, &state.root, prev)
                .await?;
            if let Err(error) = self.replace_library(&state, &staging.0) {
                let err = match self.skill_library.restore_overlay(checkpoint) {
                    Ok(()) => error,
                    Err(re) => {
                        let _ = self.clear_skill_library_overlay();
                        CoreError::Invalid(format!(
                            "The snapshot swap failed and the overlay was cleared: {error}; restore: {re}."
                        ))
                    }
                };
                drop(moving);
                drop(writer);
                return Err(err);
            }
            drop(moving);
            drop(writer);
            self.audit(
                "workspace.cloned",
                &state.root.to_string_lossy(),
                json!({ "url": state.url, "replaced": state.snapshot }),
            )?;
            return Ok(true);
        }
    }

    fn claim_moving(&self) -> Result<MovingClaim<'_>> {
        let mut moving = self.moving_lock();
        if *moving || !self.store.active_runs()?.is_empty() {
            return Err(CoreError::RunsActive);
        }
        *moving = true;
        Ok(MovingClaim(self))
    }

    /// The swap itself. It holds the admission lock for a few renames with nothing
    /// awaited, so a run arriving now waits that long and then sees the new library.
    fn replace_library(&self, state: &WorkspaceState, staging: &Path) -> Result<()> {
        let root = &state.root;
        let old = root.with_file_name(format!("{REPLACED}{}", new_id()));
        std::fs::rename(root, &old)?;
        if let Err(error) = std::fs::rename(staging, root) {
            let _ = std::fs::rename(&old, root);
            return Err(error.into());
        }
        settle_replaced(root, &old)?;
        std::fs::create_dir_all(root.join("repo"))?;
        let mut next = state.clone();
        next.snapshot = None;
        self.save(next)
    }

    /// Asks for an attempt now, as a person checking for updates does.
    pub(in crate::project::workspace) fn wake_upgrade(&self) {
        self.upgrade_wake.notify_one();
    }

    /// What provisioning left beside the library.
    #[cfg(test)]
    pub(in crate::project::workspace) fn leftovers(
        data: &Path,
    ) -> std::collections::HashSet<String> {
        std::fs::read_dir(data)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(STAGING))
            .collect()
    }
}

struct MovingClaim<'a>(&'a Workspace);

impl Drop for MovingClaim<'_> {
    fn drop(&mut self) {
        *self.0.moving_lock() = false;
    }
}

impl Core {
    /// Keeps trying for a real clone, quietly, with growing gaps, for as long as there
    /// is a snapshot. It stays off the network when told to, unless a person asks.
    pub async fn run_library_upgrades(&self, stop: CancellationToken) {
        if !self.config.engines.lookup_latest {
            return;
        }
        let mut gap = FIRST_ATTEMPT;
        loop {
            let asked = tokio::select! {
                () = stop.cancelled() => return,
                () = tokio::time::sleep(gap) => false,
                () = self.workspace.upgrade_wake.notified() => true,
            };
            if self.workspace.root().is_err()
                && let Err(error) = self.workspace.provision().await
            {
                tracing::warn!("the library is not in place yet: {error}");
            }
            let allowed = self
                .store
                .settings()
                .is_ok_and(|settings| settings.background_update_checks != Some(false));
            if !(asked || allowed) {
                continue;
            }
            let attempt = tokio::select! {
                () = stop.cancelled() => return,
                attempt = self.workspace.upgrade_snapshot(true) => attempt,
            };
            match attempt {
                Ok(_) => return,
                Err(error) => tracing::warn!(
                    phase = "snapshot.upgrade",
                    stage = "failed",
                    code = error.code(),
                    error = %error,
                    "library provisioning"
                ),
            }
            gap = (gap * 2).min(LONGEST_GAP);
        }
    }
}

fn is_disposable_status_line(line: &str) -> bool {
    let Some((code, raw_path)) = line.split_at_checked(3) else {
        return false;
    };
    let path = raw_path
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw_path);
    let trimmed = path.trim_end_matches('/');
    if matches!(code, "!! " | "?? ") {
        if trimmed == "repo" || trimmed.starts_with("repo/") {
            return true;
        }
        let is_ds_store = trimmed == ".DS_Store" || trimmed.ends_with("/.DS_Store");
        let is_pycache = trimmed.split('/').any(|segment| segment == "__pycache__");
        let is_pyc = trimmed.ends_with(".pyc");
        return is_ds_store || is_pycache || is_pyc;
    }
    false
}
