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
use super::types::{
    CURRENT_FILE, CURRENT_TMP_PREFIX, LIBRARY_CACHE_DIR, PersistedCurrent, RETAINED_DIR,
    REVISIONS_DIR, STAGING_PREFIX, SkillLibraryCurrent, SkillLibraryRefresh,
    SkillLibraryRefreshOutcome, outcome,
};
use super::validate::{
    MANIFEST_NAME, MANIFEST_SCHEMA, Manifest, ValidatedLibrary, expected_digest_ok, valid_revision,
    validate_library_tree, validate_published,
};

#[derive(Default)]
struct State {
    generation: u64,
    current: Option<SkillLibraryCurrent>,
    previous_roots: BTreeMap<u64, PathBuf>,
    previous_revisions: BTreeMap<u64, String>,
    active_staging: BTreeSet<String>,
}

struct InFlight {
    sender: watch::Sender<Option<Arc<std::result::Result<SkillLibraryRefreshOutcome, String>>>>,
}

/// One shared revision cache. A `SkillService` owns one; every reader in that service
/// sees the same current revision and every concurrent refresh of the same pinned
/// revision shares one download and one publication.
pub struct SkillLibraryStore {
    cache_dir: PathBuf,
    state: Mutex<State>,
    inflight: Mutex<HashMap<String, Arc<InFlight>>>,
    publish: tokio::sync::Mutex<()>,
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
        Self {
            cache_dir,
            state: Mutex::new(state),
            inflight: Mutex::new(HashMap::new()),
            publish: tokio::sync::Mutex::new(()),
        }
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
            return state.current.as_ref().map(|current| current.root.clone());
        }
        state.previous_roots.get(&generation).cloned()
    }

    pub(crate) fn revision_for_generation(&self, generation: u64) -> Option<String> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if generation == state.generation {
            return state
                .current
                .as_ref()
                .map(|current| current.revision.clone());
        }
        state.previous_revisions.get(&generation).cloned()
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
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        remove_path_no_follow(&self.cache_dir.join(CURRENT_FILE))?;
        remove_path_no_follow(&self.cache_dir.join(RETAINED_DIR))?;
        state.generation = 0;
        state.current = None;
        state.previous_roots.clear();
        state.previous_revisions.clear();
        Ok(())
    }

    /// Fetch, validate, deduplicate and publish a pinned revision.
    pub async fn refresh(
        &self,
        request: SkillLibraryRefresh,
    ) -> Result<SkillLibraryRefreshOutcome> {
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
        self.record_current(revision, &validated, &target, published_now)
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
                self.record_current(revision, &validated, &target, false)
                    .map(Some)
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
        write_current(&self.cache_dir, revision, &validated.tree_digest)?;
        let old_generation = state.generation;
        if let Some(old) = state.current.take() {
            state.previous_roots.insert(old_generation, old.root);
            state
                .previous_revisions
                .insert(old_generation, old.revision);
        }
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

struct Staging<'a> {
    store: &'a SkillLibraryStore,
    path: PathBuf,
    name: String,
    active: bool,
}

impl<'a> Staging<'a> {
    fn new(store: &'a SkillLibraryStore, path: PathBuf) -> Result<Self> {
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

    fn disarm(&mut self) {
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

fn write_current(cache_dir: &Path, revision: &str, tree_digest: &str) -> Result<()> {
    std::fs::create_dir_all(cache_dir).map_err(|_| {
        CoreError::Invalid("The skill library cache folder could not be created.".into())
    })?;
    let current = PersistedCurrent {
        revision: revision.to_owned(),
        tree_digest: tree_digest.to_owned(),
    };
    let text = serde_json::to_vec_pretty(&current).map_err(|_| {
        CoreError::Invalid("The skill library current pointer could not be written.".into())
    })?;
    let temp = cache_dir.join(format!("{CURRENT_TMP_PREFIX}{}", new_id()));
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

/// Remove stale staging folders and temporary pointers, and load a still-valid current
/// revision. A partial stage or damaged revision is never made current.
fn recover(cache_dir: &Path, state: &mut State) -> Result<()> {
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
    if !valid_revision(&current.revision) || !expected_digest_ok(&current.tree_digest) {
        tracing::warn!(revision = %current.revision, "ignoring an invalid skill library current pointer");
        return Ok(());
    }
    let root = cache_dir.join(REVISIONS_DIR).join(&current.revision);
    match validate_published(&root, &current.revision, Some(&current.tree_digest)) {
        Ok(_) => {
            state.generation = 1;
            state.current = Some(SkillLibraryCurrent {
                revision: current.revision,
                tree_digest: current.tree_digest,
                root,
            });
        }
        Err(error) => {
            tracing::warn!(%error, revision = %current.revision, "ignoring a damaged published skill library revision");
        }
    }
    Ok(())
}
