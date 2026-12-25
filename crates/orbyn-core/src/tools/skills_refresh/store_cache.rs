//! Cache housekeeping for the skill library store: staging lifetimes, the current
//! pointer, startup recovery, validated recent revisions and bounded pruning.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};
use crate::project::workspace::remove_path_no_follow;

use super::store::{SkillLibraryStore, State};
use super::types::{
    CURRENT_FILE, CURRENT_TMP_PREFIX, OverlayCheckpoint, PersistedCurrent, RECENT_REVISIONS,
    RETAINED_DIR, REVISIONS_DIR, STAGING_PREFIX, SkillLibraryCurrent, SkillLibraryRefreshOutcome,
};
use super::validate::{expected_digest_ok, valid_revision, validate_published};

fn valid_root_name(name: &str) -> bool {
    let (revision, suffix) = name
        .split_once('@')
        .map_or((name, None), |(revision, suffix)| (revision, Some(suffix)));
    valid_revision(revision)
        && suffix.is_none_or(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

fn root_revision(name: &str) -> &str {
    name.split_once('@').map_or(name, |(revision, _)| revision)
}

/// Revisions that pruning must never remove: the current one, the validated recent set,
/// every active pin's captured revision and anything still mapped to generation 0's
/// retained root (which lives outside `revisions/` and is never a pruning candidate).
pub(super) fn keep_revisions(state: &State) -> BTreeSet<String> {
    let mut keep = BTreeSet::new();
    let dir_name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };
    if let Some(current) = &state.current
        && let Some(dir) = dir_name(&current.root)
    {
        keep.insert(dir);
    }
    keep.extend(state.recent.iter().cloned());
    for (generation, pin) in &state.pinned {
        let root = if *generation == state.generation {
            state.current.as_ref().map(|current| current.root.as_path())
        } else {
            state.previous_roots.get(generation).map(PathBuf::as_path)
        };
        if let Some(dir) = root.and_then(dir_name) {
            keep.insert(dir);
        } else if let Some(revision) = &pin.revision {
            keep.insert(revision.clone());
        }
    }
    keep
}

/// Drop revision directories outside `keep` and forget generation mappings that no
/// longer have a directory, keeping generation 0's retained root mapping.
pub(super) fn prune_unkept(cache_dir: &Path, state: &mut State) {
    let keep = keep_revisions(state);
    let revisions = cache_dir.join(REVISIONS_DIR);
    if let Ok(entries) = std::fs::read_dir(&revisions) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !keep.contains(&name)
                && let Err(error) = remove_path_no_follow(&entry.path())
            {
                tracing::warn!(%error, path = %entry.path().display(), "could not prune an old skill library revision");
            }
        }
    }
    state.previous_roots.retain(|generation, root| {
        *generation == 0
            || root
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|dir| keep.contains(dir))
    });
    state
        .previous_revisions
        .retain(|generation, _| *generation == 0 || state.previous_roots.contains_key(generation));
    state.recent.retain(|dir| keep.contains(dir));
}

/// Removes stale stage folders however their owner ended.
pub(super) struct Staging<'a> {
    pub(super) store: &'a SkillLibraryStore,
    pub(super) path: PathBuf,
    name: String,
    active: bool,
}

impl<'a> Staging<'a> {
    pub(super) fn new(store: &'a SkillLibraryStore, path: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&path).map_err(|_| {
            CoreError::Invalid("The skill library staging folder could not be created.".into())
        })?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        store
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_staging
            .insert(name.clone());
        Ok(Self {
            store,
            path,
            name,
            active: true,
        })
    }

    pub(super) fn disarm_locked(&mut self, state: &mut State) {
        self.active = false;
        state.active_staging.remove(&self.name);
    }
}

impl Drop for Staging<'_> {
    fn drop(&mut self) {
        if self.active {
            self.store
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .active_staging
                .remove(&self.name);
            if let Err(error) = remove_path_no_follow(&self.path) {
                tracing::warn!(%error, path = %self.path.display(), "could not remove a skill library staging folder");
            }
        }
    }
}

/// Writes the current pointer atomically, including the bounded recent revision list.
pub(super) fn write_current(
    cache_dir: &Path,
    revision: &str,
    tree_digest: &str,
    recent: &[String],
    root: Option<&str>,
) -> Result<()> {
    std::fs::create_dir_all(cache_dir).map_err(|_| {
        CoreError::Invalid("The skill library cache folder could not be created.".into())
    })?;
    let current = PersistedCurrent {
        revision: revision.to_owned(),
        tree_digest: tree_digest.to_owned(),
        root: root.map(str::to_owned),
        recent: recent.to_vec(),
    };
    let text = serde_json::to_vec_pretty(&current).map_err(|_| {
        CoreError::Invalid("The skill library current pointer could not be written.".into())
    })?;
    let temp = cache_dir.join(format!("{CURRENT_TMP_PREFIX}{}", crate::util::new_id()));
    let destination = cache_dir.join(CURRENT_FILE);
    std::fs::write(&temp, text).map_err(|_| {
        CoreError::Invalid("The skill library current pointer could not be written.".into())
    })?;
    if std::fs::rename(&temp, &destination).is_err() {
        // Windows cannot replace an existing file by rename; the pointer is only a hint
        // and an interrupted swap falls back to the workspace root on the next start.
        let _ = std::fs::remove_file(&destination);
        if let Err(error) = std::fs::rename(&temp, &destination) {
            let _ = std::fs::remove_file(&temp);
            return Err(CoreError::Invalid(format!(
                "The skill library current pointer could not be saved: {error}."
            )));
        }
    }
    Ok(())
}

/// Remove stale staging folders, temporary pointers and the generation-0 copy, then
/// load only the still-valid current revision and its validated recent revisions.
/// Anything else in `revisions/` is pruned once `open` runs `prune_unkept`.
pub(super) fn recover(cache_dir: &Path, state: &mut State) -> Result<()> {
    let entries = match std::fs::read_dir(cache_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == RETAINED_DIR
            || name.starts_with(STAGING_PREFIX)
            || name.starts_with(CURRENT_TMP_PREFIX)
        {
            let _ = remove_path_no_follow(&entry.path());
        }
    }
    let Ok(bytes) = std::fs::read(cache_dir.join(CURRENT_FILE)) else {
        return Ok(());
    };
    let Ok(current) = serde_json::from_slice::<PersistedCurrent>(&bytes) else {
        tracing::warn!("ignoring an unreadable skill library current pointer");
        return Ok(());
    };
    let revisions = cache_dir.join(REVISIONS_DIR);
    let root_name = current
        .root
        .clone()
        .unwrap_or_else(|| current.revision.clone());
    let mut active = if valid_revision(&current.revision)
        && valid_root_name(&root_name)
        && expected_digest_ok(&current.tree_digest)
    {
        let root = revisions.join(&root_name);
        match validate_published(&root, &current.revision, Some(&current.tree_digest)) {
            Ok(_) => Some(SkillLibraryCurrent {
                revision: current.revision.clone(),
                tree_digest: current.tree_digest.clone(),
                root,
            }),
            Err(error) => {
                tracing::warn!(%error, revision = %current.revision, "ignoring a damaged published skill library revision");
                None
            }
        }
    } else {
        tracing::warn!(revision = %current.revision, "ignoring an invalid skill library current pointer");
        None
    };
    let mut recent = Vec::new();
    for dir in current.recent {
        let revision = root_revision(&dir).to_owned();
        if revision == current.revision
            || active.as_ref().map(|current| current.revision.as_str()) == Some(revision.as_str())
            || recent.contains(&dir)
            || (active.is_some() && recent.len() >= RECENT_REVISIONS)
            || !valid_root_name(&dir)
        {
            continue;
        }
        let root = revisions.join(&dir);
        match validate_published(&root, &revision, None) {
            Ok((validated, manifest)) => {
                if active.is_none() {
                    tracing::warn!(damaged = %current.revision, promoted = %manifest.revision, "promoted recent skill library revision");
                    active = Some(SkillLibraryCurrent {
                        revision: manifest.revision,
                        tree_digest: validated.tree_digest,
                        root,
                    });
                } else {
                    recent.push(dir);
                }
            }
            Err(error) => {
                tracing::warn!(%error, %revision, "discarding an unverified recent skill library revision");
                let _ = remove_path_no_follow(&root);
            }
        }
    }
    let Some(active) = active else {
        return Ok(());
    };
    let root = active.root.file_name().and_then(|name| name.to_str());
    let root = root.filter(|name| *name != active.revision);
    if let Err(error) = write_current(
        cache_dir,
        &active.revision,
        &active.tree_digest,
        &recent,
        root,
    ) {
        tracing::warn!(%error, "could not rewrite the skill library current pointer after recovery");
    }
    state.generation = 1;
    state.recent = recent;
    state.current = Some(active);
    Ok(())
}

pub(super) async fn copy_retained_generation(cache_dir: &Path, root: &Path) -> Result<PathBuf> {
    let source = root.to_path_buf();
    let retained = cache_dir
        .join(RETAINED_DIR)
        .join(format!("generation-0-{}", crate::util::new_id()));
    let dest = retained.clone();
    let copy =
        tokio::task::spawn_blocking(move || super::fetch::copy_retained_library(&source, &dest))
            .await
            .map_err(|e| CoreError::Invalid(format!("Retain failed: {e}.")))?;
    if let Err(err) = copy {
        let _ = remove_path_no_follow(&retained);
        return Err(err);
    }
    Ok(retained)
}

pub(super) fn publish_rebuilt(
    staging: &mut Staging<'_>,
    state: &mut State,
    revisions: &Path,
    revision: &str,
) -> Result<PathBuf> {
    tracing::warn!(
        revision,
        "publishing rebuilt skill library revision at a fresh path"
    );
    let fresh = revisions.join(format!("{revision}@{}", crate::util::new_id()));
    std::fs::rename(&staging.path, &fresh).map_err(|error| {
        CoreError::Invalid(format!(
            "The validated skill library revision could not be published: {error}."
        ))
    })?;
    staging.disarm_locked(state);
    Ok(fresh)
}

impl SkillLibraryStore {
    /// Keep a private copy of the workspace library for generation 0 pins before the
    /// workspace root moves. A no-op once generation 0 already has its own root, and
    /// when the workspace root is not present (there is nothing to preserve).
    pub(crate) async fn retain_workspace_generation(
        &self,
        root: &Path,
        rev: Option<&str>,
    ) -> Result<()> {
        if self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .previous_roots
            .contains_key(&0)
            || !root.is_dir()
        {
            return Ok(());
        }
        let retained = copy_retained_generation(&self.cache_dir, root).await?;
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.previous_roots.contains_key(&0) {
            drop(state);
            let _ = remove_path_no_follow(&retained);
            return Ok(());
        }
        state.previous_roots.insert(0, retained);
        if let Some(rev) = rev {
            state.previous_revisions.insert(0, rev.to_owned());
        }
        Ok(())
    }

    /// Reuse an already published revision after validating its manifest and files.
    pub(super) fn reuse_published(
        &self,
        revision: &str,
        expected_digest: Option<&str>,
    ) -> Result<Option<SkillLibraryRefreshOutcome>> {
        let target = self
            .current()
            .filter(|current| current.revision == revision)
            .map_or_else(
                || self.cache_dir.join(REVISIONS_DIR).join(revision),
                |current| current.root,
            );
        if !target.exists() {
            return Ok(None);
        }
        match validate_published(&target, revision, None) {
            Ok((validated, _manifest)) => {
                if let Some(expected) = expected_digest
                    && validated.tree_digest != expected
                {
                    tracing::warn!(revision, cached = %validated.tree_digest, expected, "cached skill library digest mismatch; rebuilding");
                    return Ok(None);
                }
                let outcome = self.record_current(revision, &validated, &target, false)?;
                self.prune_published();
                Ok(Some(outcome))
            }
            Err(error) => {
                tracing::warn!(%error, revision, "discarding a damaged published skill library revision");
                remove_path_no_follow(&target).map_err(|_| {
                    CoreError::Invalid(
                        "The damaged skill library revision could not be removed.".into(),
                    )
                })?;
                Ok(None)
            }
        }
    }

    /// Holds the publication lock that readers use while scanning or reading a root.
    pub(crate) fn read_files(&self) -> std::sync::RwLockReadGuard<'_, ()> {
        self.files
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Pin the current generation in the same state lock that reads it, so a rebuild
    /// cannot advance the generation between the read and the pin.
    pub(crate) fn pin_current_generation(&self) -> u64 {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let generation = state.generation;
        let revision = state
            .current
            .as_ref()
            .map(|current| current.revision.clone());
        let entry = state.pinned.entry(generation).or_default();
        entry.count += 1;
        if entry.revision.is_none() {
            entry.revision = revision;
        }
        generation
    }

    pub(crate) fn current_root(&self) -> Option<PathBuf> {
        self.current().map(|current| current.root)
    }

    pub(crate) fn current_revision(&self) -> Option<String> {
        self.current().map(|current| current.revision)
    }

    /// The overlay state before a publication, for restoring the previous pointer when
    /// a later root move fails.
    pub(crate) fn checkpoint(&self) -> OverlayCheckpoint {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        OverlayCheckpoint {
            generation: state.generation,
            current: state.current.clone(),
            recent: state.recent.clone(),
            previous_roots: state.previous_roots.clone(),
            previous_revisions: state.previous_revisions.clone(),
        }
    }

    /// Put back a checkpoint's pointer and generation mappings without rewinding a
    /// generation or pin created after it. Pins and active stages stay untouched.
    pub(crate) fn restore_overlay(&self, checkpoint: OverlayCheckpoint) -> Result<()> {
        let _files = self
            .files
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut checkpoint = checkpoint;
        let revisions = self.cache_dir.join(REVISIONS_DIR);
        checkpoint.current = checkpoint.current.filter(|current| {
            match validate_published(&current.root, &current.revision, Some(&current.tree_digest)) {
                Ok(_) => true,
                Err(error) => {
                    tracing::warn!(%error, revision = %current.revision, path = %current.root.display(), "discarding an unavailable restored skill library root");
                    false
                }
            }
        });
        checkpoint
            .recent
            .retain(|dir| valid_root_name(dir) && revisions.join(dir).is_dir());
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut previous_roots = state.previous_roots.clone();
        let mut previous_revisions = state.previous_revisions.clone();
        for (generation, root) in &checkpoint.previous_roots {
            previous_roots
                .entry(*generation)
                .or_insert_with(|| root.clone());
        }
        for (generation, revision) in &checkpoint.previous_revisions {
            previous_revisions
                .entry(*generation)
                .or_insert_with(|| revision.clone());
        }
        let mut generation = state.generation;
        if state.generation > checkpoint.generation {
            if let Some(current) = &checkpoint.current {
                previous_roots.insert(checkpoint.generation, current.root.clone());
                previous_revisions.insert(checkpoint.generation, current.revision.clone());
            }
            if let Some(live) = &state.current
                && state
                    .pinned
                    .get(&state.generation)
                    .is_some_and(|pin| pin.count > 0)
            {
                previous_roots.insert(state.generation, live.root.clone());
                previous_revisions.insert(state.generation, live.revision.clone());
                generation += 1;
            }
        }
        let current = checkpoint.current;
        let recent = checkpoint.recent;
        match &current {
            Some(current) => {
                let root = current.root.file_name().and_then(|name| name.to_str());
                let root = root.filter(|name| *name != current.revision);
                write_current(
                    &self.cache_dir,
                    &current.revision,
                    &current.tree_digest,
                    &recent,
                    root,
                )?
            }
            None => remove_path_no_follow(&self.cache_dir.join(CURRENT_FILE))?,
        }
        state.generation = generation;
        state.previous_roots = previous_roots;
        state.previous_revisions = previous_revisions;
        state.current = current;
        state.recent = recent;
        drop(state);
        drop(_files);
        self.prune_published();
        Ok(())
    }
}
