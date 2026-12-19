//! Cache housekeeping for the skill library store: staging lifetimes, the current
//! pointer, startup recovery, validated recent revisions and bounded pruning.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};
use crate::project::workspace::remove_path_no_follow;

use super::store::{SkillLibraryStore, State};
use super::types::{
    CURRENT_FILE, CURRENT_TMP_PREFIX, PersistedCurrent, RECENT_REVISIONS, RETAINED_DIR,
    REVISIONS_DIR, STAGING_PREFIX, SkillLibraryCurrent,
};
use super::validate::{expected_digest_ok, valid_revision, validate_published};

/// Revisions that pruning must never remove: the current one, the validated recent set,
/// every active pin's captured revision and anything still mapped to generation 0's
/// retained root (which lives outside `revisions/` and is never a pruning candidate).
pub(super) fn keep_revisions(state: &State) -> BTreeSet<String> {
    let mut keep = BTreeSet::new();
    if let Some(current) = &state.current {
        keep.insert(current.revision.clone());
    }
    keep.extend(state.recent.iter().cloned());
    for (generation, pin) in &state.pinned {
        let revision = pin
            .revision
            .clone()
            .or_else(|| state.previous_revisions.get(generation).cloned())
            .or_else(|| {
                (*generation == state.generation)
                    .then(|| {
                        state
                            .current
                            .as_ref()
                            .map(|current| current.revision.clone())
                    })
                    .flatten()
            });
        if let Some(revision) = revision {
            keep.insert(revision);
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
    let previous = state.previous_revisions.clone();
    state.previous_roots.retain(|generation, _| {
        *generation == 0
            || previous
                .get(generation)
                .is_some_and(|rev| keep.contains(rev))
    });
    state
        .previous_revisions
        .retain(|generation, revision| *generation == 0 || keep.contains(revision));
    state.recent.retain(|revision| keep.contains(revision));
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

    pub(super) fn disarm(&mut self) {
        self.active = false;
        self.store
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_staging
            .remove(&self.name);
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
) -> Result<()> {
    std::fs::create_dir_all(cache_dir).map_err(|_| {
        CoreError::Invalid("The skill library cache folder could not be created.".into())
    })?;
    let current = PersistedCurrent {
        revision: revision.to_owned(),
        tree_digest: tree_digest.to_owned(),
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
    let mut active = if valid_revision(&current.revision)
        && expected_digest_ok(&current.tree_digest)
    {
        let root = revisions.join(&current.revision);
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
    for revision in current.recent {
        if revision == current.revision
            || active.as_ref().map(|c| c.revision.as_str()) == Some(revision.as_str())
            || recent.contains(&revision)
            || (active.is_some() && recent.len() >= RECENT_REVISIONS)
            || !valid_revision(&revision)
        {
            continue;
        }
        let root = revisions.join(&revision);
        match validate_published(&root, &revision, None) {
            Ok((validated, _)) => {
                if active.is_none() {
                    tracing::warn!(damaged = %current.revision, promoted = %revision, "promoted recent skill library revision");
                    active = Some(SkillLibraryCurrent {
                        revision,
                        tree_digest: validated.tree_digest,
                        root,
                    });
                } else {
                    recent.push(revision);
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
    if let Err(error) = write_current(cache_dir, &active.revision, &active.tree_digest, &recent) {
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
}
