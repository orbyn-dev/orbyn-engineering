//! The one index owner: coalesced rescans and atomic snapshot publication.

use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};

use crate::error::Result;
use crate::tools::local_skills::LocalSkills;

use super::scan::build;
use super::types::SkillIndex;
/// The one index owner inside a SkillService. Concurrent callers share one scan; a scan
/// is published only after it completes.
#[derive(Default)]
pub struct SkillIndexStore {
    cached: RwLock<Option<Arc<SkillIndex>>>,
    scanning: Mutex<()>,
}

impl SkillIndexStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// The current index, rescanning only when file metadata changed or the last scan
    /// was incomplete.
    pub fn snapshot(
        &self,
        library_root: Option<&Path>,
        local: &LocalSkills,
    ) -> Result<Arc<SkillIndex>> {
        self.load(library_root, local, false)
    }

    /// Rescan even when metadata looks unchanged, for a recovery or digest mismatch.
    pub fn refresh(
        &self,
        library_root: Option<&Path>,
        local: &LocalSkills,
    ) -> Result<Arc<SkillIndex>> {
        self.load(library_root, local, true)
    }

    fn current(&self) -> Option<Arc<SkillIndex>> {
        self.cached
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn load(
        &self,
        library_root: Option<&Path>,
        local: &LocalSkills,
        force: bool,
    ) -> Result<Arc<SkillIndex>> {
        if !force
            && let Some(index) = self.current()
            && index.is_current(library_root, local)
        {
            return Ok(index);
        }
        let _scanning = self
            .scanning
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Another worker may have published while this one waited.
        if !force
            && let Some(index) = self.current()
            && index.is_current(library_root, local)
        {
            return Ok(index);
        }
        let previous = self.current();
        let scans = previous.as_ref().map_or(0, |index| index.scans) + 1;
        let body_reads = previous.as_ref().map_or(0, |index| index.body_reads);
        let referenced_reads = previous.as_ref().map_or(0, |index| index.referenced_reads);
        match build(
            library_root,
            local,
            previous.as_deref(),
            body_reads,
            referenced_reads,
        ) {
            Ok(built) => {
                let (by_name, listed_library_set, cached_digest) =
                    SkillIndex::build_lookups(&built.entries, &built.listed_library);
                let index = Arc::new(SkillIndex {
                    generation: previous.as_ref().map_or(1, |index| index.generation + 1),
                    complete: built.complete,
                    entries: built.entries,
                    listed_library: built.listed_library,
                    listed_library_set,
                    by_name,
                    cached_digest,
                    omitted: built.omitted,
                    scans,
                    body_reads: built.body_reads,
                    referenced_reads: built.referenced_reads,
                    fingerprint: built.fingerprint,
                });
                *self
                    .cached
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(index.clone());
                Ok(index)
            }
            Err(error) => match previous {
                Some(previous) => {
                    tracing::warn!(%error, "the skills index scan failed; keeping the previous index");
                    Ok(previous)
                }
                None => Err(error),
            },
        }
    }
}
