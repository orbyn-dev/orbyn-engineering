//! The shared skill library revision cache: one in-flight refresh per pinned revision,
//! atomic publication, current pointer persistence and stale-stage recovery.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tokio::sync::watch;

use crate::error::{CoreError, Result};
use crate::project::workspace::remove_path_no_follow;
use crate::util::new_id;

use super::fetch::{SkillLibraryFetcher, copy_tree, fetcher_for};
use super::store_cache::{Staging, prune_unkept, recover, write_current};
use super::types::{
    CURRENT_FILE, CURRENT_TMP_PREFIX, LIBRARY_CACHE_DIR, OverlayCheckpoint, RECENT_REVISIONS,
    RETAINED_DIR, REVISIONS_DIR, STAGING_PREFIX, SkillLibraryCurrent, SkillLibraryRefresh,
    SkillLibraryRefreshOutcome, outcome,
};
use super::validate::{
    MANIFEST_NAME, MANIFEST_SCHEMA, Manifest, ValidatedLibrary, expected_digest_ok,
    validate_library_tree, validate_published,
};

#[derive(Default)]
pub(super) struct State {
    pub(super) generation: u64,
    pub(super) current: Option<SkillLibraryCurrent>,
    pub(super) previous_roots: BTreeMap<u64, PathBuf>,
    pub(super) previous_revisions: BTreeMap<u64, String>,
    pub(super) active_staging: BTreeSet<String>,
    /// Recently published revisions, newest first, bounded by `RECENT_REVISIONS`.
    pub(super) recent: Vec<String>,
    /// Active pin generations and the revision each mapped to when first pinned.
    pub(super) pinned: BTreeMap<u64, PinnedGeneration>,
}

#[derive(Default)]
pub(super) struct PinnedGeneration {
    pub(super) count: usize,
    pub(super) revision: Option<String>,
}

struct InFlight {
    sender: watch::Sender<Option<Arc<std::result::Result<SkillLibraryRefreshOutcome, String>>>>,
}

/// One shared revision cache. A `SkillService` owns one; every reader in that service
/// sees the same current revision and every concurrent refresh of the same pinned
/// revision shares one download and one publication.
pub struct SkillLibraryStore {
    pub(super) cache_dir: PathBuf,
    pub(super) state: Mutex<State>,
    inflight: Mutex<HashMap<String, Arc<InFlight>>>,
    publish: tokio::sync::Mutex<()>,
    #[cfg(test)]
    fail_next_refresh: Mutex<Option<String>>,
}

impl SkillLibraryStore {
    /// Open the cache under `<data>/skill-library`, recover stale staging folders, and
    /// load the last published revision only when its manifest and files still validate.
    pub fn open(data_dir: &Path) -> Self {
        let cache_dir = data_dir.join(LIBRARY_CACHE_DIR);
        let mut state = State::default();
        if let Err(error) = recover(&cache_dir, &mut state) {
            tracing::warn!(%error, "could not recover the published skill library revision; using the workspace library");
        }
        let store = Self {
            cache_dir,
            state: Mutex::new(state),
            inflight: Mutex::new(HashMap::new()),
            publish: tokio::sync::Mutex::new(()),
            #[cfg(test)]
            fail_next_refresh: Mutex::new(None),
        };
        store.prune_published();
        store
    }

    pub(crate) fn generation(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .generation
    }

    pub(crate) fn current(&self) -> Option<SkillLibraryCurrent> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .current
            .clone()
    }

    pub(crate) fn current_root(&self) -> Option<PathBuf> {
        self.current().map(|current| current.root)
    }

    pub(crate) fn current_revision(&self) -> Option<String> {
        self.current().map(|current| current.revision)
    }

    /// The root an assignment pinned at `generation` must read. `None` means the caller
    /// falls back to the workspace library root (generation 0 before any overlay).
    pub(crate) fn root_for_generation(&self, generation: u64) -> Option<PathBuf> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if generation == state.generation {
            if let Some(current) = &state.current {
                return Some(current.root.clone());
            }
        }
        state.previous_roots.get(&generation).cloned()
    }

    pub(crate) fn revision_for_generation(&self, generation: u64) -> Option<String> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if generation == state.generation {
            if let Some(current) = &state.current {
                return Some(current.revision.clone());
            }
        }
        state.previous_revisions.get(&generation).cloned()
    }

    fn revision_locked(state: &State, generation: u64) -> Option<String> {
        if generation == state.generation {
            return state
                .current
                .as_ref()
                .map(|current| current.revision.clone());
        }
        state.previous_revisions.get(&generation).cloned()
    }

    /// Count one active attempt pinned to `generation`, remembering the revision it
    /// resolved so pruning never removes a directory an active pin still reads.
    pub(crate) fn pin_generation(&self, generation: u64) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let revision = Self::revision_locked(&state, generation);
        let entry = state.pinned.entry(generation).or_default();
        entry.count += 1;
        if entry.revision.is_none() {
            entry.revision = revision;
        }
    }

    /// Release one active attempt; when the last attempt for a generation ends, prune
    /// older unreferenced revisions.
    pub(crate) fn unpin_generation(&self, generation: u64) {
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(entry) = state.pinned.get_mut(&generation) {
                entry.count = entry.count.saturating_sub(1);
                if entry.count == 0 {
                    state.pinned.remove(&generation);
                }
            }
        }
        self.prune_published();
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

    /// Put back a checkpoint's pointer and generation mappings, then prune what no
    /// longer belongs to the restored state. Pins and active stages are untouched.
    pub(crate) fn restore_overlay(&self, checkpoint: OverlayCheckpoint) -> Result<()> {
        match &checkpoint.current {
            Some(current) => write_current(
                &self.cache_dir,
                &current.revision,
                &current.tree_digest,
                &checkpoint.recent,
            )?,
            None => remove_path_no_follow(&self.cache_dir.join(CURRENT_FILE))?,
        }
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.generation = checkpoint.generation;
            state.current = checkpoint.current;
            state.recent = checkpoint.recent;
            state.previous_roots = checkpoint.previous_roots;
            state.previous_revisions = checkpoint.previous_revisions;
        }
        self.prune_published();
        Ok(())
    }

    /// Delete published revision directories not needed by the current revision, the
    /// recent set, a retained generation-0 root or an active pin, and forget their
    /// generation mappings. Safe to call at any time under the publish order.
    pub(crate) fn prune_published(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        prune_unkept(&self.cache_dir, &mut state);
    }

    /// Test-only deterministic refresh failure, used by rollback/update failure tests.
    #[cfg(test)]
    pub(crate) fn fail_next_refresh_for_test(&self, message: &str) {
        *self
            .fail_next_refresh
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(message.to_owned());
    }

    /// Keep a private copy of the workspace library for generation 0 pins before the
    /// workspace root moves. A no-op once generation 0 already has its own root, and
    /// when the workspace root is not present (there is nothing to preserve).
    pub(crate) fn retain_workspace_generation(
        &self,
        workspace_root: &Path,
        revision: Option<&str>,
    ) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.previous_roots.contains_key(&0) || !workspace_root.is_dir() {
            return Ok(());
        }
        let retained = self
            .cache_dir
            .join(RETAINED_DIR)
            .join(format!("generation-0-{}", new_id()));
        copy_tree(workspace_root, &retained, true)?;
        state.previous_roots.insert(0, retained);
        if let Some(revision) = revision {
            state.previous_revisions.insert(0, revision.to_owned());
        }
        Ok(())
    }

    /// Forget the overlay and fall back to the workspace library. Used when a different
    /// library is installed, adopted or reset; active pins cannot survive that move.
    pub(crate) fn clear_overlay(&self) -> Result<()> {
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let keep_retained = state.pinned.contains_key(&0);
            remove_path_no_follow(&self.cache_dir.join(CURRENT_FILE))?;
            if !keep_retained {
                remove_path_no_follow(&self.cache_dir.join(RETAINED_DIR))?;
            }
            state.generation = 0;
            state.current = None;
            state.recent.clear();
            state.previous_roots.clear();
            state.previous_revisions.clear();
        }
        // Active pins keep their revision directories and any retained generation-0
        // copy; everything else older than the recent set goes.
        self.prune_published();
        Ok(())
    }

    /// Fetch, validate, deduplicate and publish a pinned revision.
    pub async fn refresh(
        &self,
        request: SkillLibraryRefresh,
    ) -> Result<SkillLibraryRefreshOutcome> {
        #[cfg(test)]
        if let Some(message) = self
            .fail_next_refresh
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            return Err(CoreError::Invalid(message));
        }
        let fetcher = fetcher_for(&request.source);
        self.refresh_with_fetcher(
            fetcher,
            &request.revision,
            request.expected_digest.as_deref(),
        )
        .await
    }

    pub(super) async fn refresh_with_fetcher(
        &self,
        fetcher: Arc<dyn SkillLibraryFetcher>,
        revision: &str,
        expected_digest: Option<&str>,
    ) -> Result<SkillLibraryRefreshOutcome> {
        if let Some(expected) = expected_digest
            && !expected_digest_ok(expected)
        {
            return Err(CoreError::Invalid(
                "The pinned skill library digest is not a SHA-256 hex digest.".into(),
            ));
        }
        fetcher.validate_request(revision)?;
        let key = format!(
            "{}\0{}\0{}",
            fetcher.source_key(),
            revision,
            expected_digest.unwrap_or("")
        );
        let existing = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
            .cloned();
        if let Some(entry) = existing {
            let mut receiver = entry.sender.subscribe();
            let value = receiver
                .wait_for(|value| value.is_some())
                .await
                .map_err(|_| {
                    CoreError::Invalid(
                        "The skill library refresh stopped before it finished.".into(),
                    )
                })?;
            let shared = value.as_ref().cloned().ok_or_else(|| {
                CoreError::Invalid("The skill library refresh stopped before it finished.".into())
            })?;
            return shared.as_ref().clone().map_err(CoreError::Invalid);
        }
        let (sender, _receiver) = watch::channel(None);
        let entry = Arc::new(InFlight { sender });
        self.inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key.clone(), entry.clone());
        let _guard = InFlightGuard {
            store: self,
            key,
            entry: entry.clone(),
        };
        let result = self.run_refresh(fetcher, revision, expected_digest).await;
        let shared = Arc::new(result.map_err(|error| error.public_message()));
        entry.sender.send_replace(Some(shared.clone()));
        shared.as_ref().clone().map_err(CoreError::Invalid)
    }

    async fn run_refresh(
        &self,
        fetcher: Arc<dyn SkillLibraryFetcher>,
        revision: &str,
        expected_digest: Option<&str>,
    ) -> Result<SkillLibraryRefreshOutcome> {
        self.clean_orphan_staging();
        let _publish = self.publish.lock().await;
        if let Some(outcome) = self.reuse_published(revision, expected_digest)? {
            return Ok(outcome);
        }
        let revisions = self.cache_dir.join(REVISIONS_DIR);
        std::fs::create_dir_all(&revisions).map_err(|_| {
            CoreError::Invalid("The skill library cache folder could not be created.".into())
        })?;
        let name = format!("{STAGING_PREFIX}{}", new_id());
        let mut staging = Staging::new(self, self.cache_dir.join(&name))?;
        fetcher.fetch(revision, &staging.path).await?;
        let validated = validate_library_tree(&staging.path)?;
        if let Some(expected) = expected_digest
            && validated.tree_digest != expected
        {
            return Err(CoreError::Invalid(format!(
                "The downloaded skill library does not match the pinned digest (hash mismatch): expected {expected}, got {}.",
                validated.tree_digest
            )));
        }
        let manifest = Manifest {
            schema_version: MANIFEST_SCHEMA,
            revision: revision.to_owned(),
            tree_digest: validated.tree_digest.clone(),
            skills: validated.skills.clone(),
            files: validated.files.clone(),
        };
        let manifest = serde_json::to_vec_pretty(&manifest).map_err(|_| {
            CoreError::Invalid("The skill library manifest could not be written.".into())
        })?;
        std::fs::write(staging.path.join(MANIFEST_NAME), manifest).map_err(|_| {
            CoreError::Invalid("The skill library manifest could not be written.".into())
        })?;

        let target = revisions.join(revision);
        let mut published_now = false;
        let existing = if target.exists() {
            match validate_published(&target, revision, None) {
                Ok((existing, _manifest)) => Some(existing),
                Err(error) => {
                    tracing::warn!(%error, revision, "discarding a damaged published skill library revision");
                    remove_path_no_follow(&target).map_err(|_| {
                        CoreError::Invalid(
                            "The damaged skill library revision could not be removed.".into(),
                        )
                    })?;
                    None
                }
            }
        } else {
            None
        };
        if let Some(existing) = existing {
            if existing.tree_digest != validated.tree_digest {
                return Err(CoreError::Invalid(format!(
                    "The skill library revision {revision} is already published with different content."
                )));
            }
        } else {
            match std::fs::rename(&staging.path, &target) {
                Ok(()) => {
                    staging.disarm();
                    published_now = true;
                }
                Err(error) => {
                    // Another process may have published this revision between the check and
                    // the rename; keep its directory when it validates to the same content.
                    if target.exists() {
                        let (existing, _) = validate_published(&target, revision, None)?;
                        if existing.tree_digest != validated.tree_digest {
                            return Err(CoreError::Invalid(format!(
                                "The skill library revision {revision} was published with different content."
                            )));
                        }
                    } else {
                        return Err(CoreError::Invalid(format!(
                            "The validated skill library revision could not be published: {error}."
                        )));
                    }
                }
            }
        }
        let outcome = self.record_current(revision, &validated, &target, published_now)?;
        self.prune_published();
        Ok(outcome)
    }

    /// Reuse an already published revision after validating its manifest and files.
    fn reuse_published(
        &self,
        revision: &str,
        expected_digest: Option<&str>,
    ) -> Result<Option<SkillLibraryRefreshOutcome>> {
        let target = self.cache_dir.join(REVISIONS_DIR).join(revision);
        if !target.exists() {
            return Ok(None);
        }
        match validate_published(&target, revision, None) {
            Ok((validated, _manifest)) => {
                if let Some(expected) = expected_digest
                    && validated.tree_digest != expected
                {
                    return Err(CoreError::Invalid(format!(
                        "The published skill library revision {revision} does not match the pinned digest (hash mismatch)."
                    )));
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

    fn record_current(
        &self,
        revision: &str,
        validated: &ValidatedLibrary,
        target: &Path,
        published: bool,
    ) -> Result<SkillLibraryRefreshOutcome> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(current) = &state.current
            && current.revision == revision
            && current.root == target
        {
            return Ok(outcome(
                revision,
                validated,
                state.generation,
                published,
                !published,
            ));
        }
        let mut recent = state.recent.clone();
        if let Some(old) = state.current.as_ref() {
            recent.retain(|entry| entry != &old.revision);
            if old.revision != revision {
                recent.insert(0, old.revision.clone());
            }
        }
        recent.retain(|entry| entry != revision);
        recent.truncate(RECENT_REVISIONS);
        write_current(&self.cache_dir, revision, &validated.tree_digest, &recent)?;
        let old_generation = state.generation;
        if let Some(old) = state.current.take() {
            state.previous_roots.insert(old_generation, old.root);
            state
                .previous_revisions
                .insert(old_generation, old.revision);
        }
        state.recent = recent;
        state.generation = old_generation + 1;
        state.current = Some(SkillLibraryCurrent {
            revision: revision.to_owned(),
            tree_digest: validated.tree_digest.clone(),
            root: target.to_path_buf(),
        });
        Ok(outcome(
            revision,
            validated,
            state.generation,
            published,
            !published,
        ))
    }

    fn clean_orphan_staging(&self) {
        let active: BTreeSet<String> = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_staging
            .clone();
        let Ok(entries) = std::fs::read_dir(&self.cache_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let orphan = (name.starts_with(STAGING_PREFIX) && !active.contains(&name))
                || name.starts_with(CURRENT_TMP_PREFIX);
            if orphan && let Err(error) = remove_path_no_follow(&entry.path()) {
                tracing::warn!(%error, path = %entry.path().display(), "could not remove a stale skill library stage");
            }
        }
    }
}

struct InFlightGuard<'a> {
    store: &'a SkillLibraryStore,
    key: String,
    entry: Arc<InFlight>,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        let mut map = self
            .store
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if map
            .get(&self.key)
            .is_some_and(|current| Arc::ptr_eq(current, &self.entry))
        {
            map.remove(&self.key);
        }
    }
}
