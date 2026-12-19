//! Workspace-side publication into the validated skill-library overlay. A library update,
//! upgrade or rollback publishes its target revision before the live root moves, so the
//! SkillService current pointer switches atomically and old pins keep their generation.

use std::path::Path;
use std::sync::Arc;

use crate::error::Result;
use crate::tools::skills_refresh::{
    SkillLibraryRefresh, SkillLibraryRefreshOutcome, SkillLibrarySource, SkillLibraryStore,
};

use super::Workspace;

impl Workspace {
    /// The validated revision cache shared with `SkillService`.
    pub(crate) fn skill_library(&self) -> Arc<SkillLibraryStore> {
        self.skill_library.clone()
    }

    /// Drop the overlay and read the workspace root again; used when another library is
    /// installed, adopted or reset.
    pub(crate) fn clear_skill_library_overlay(&self) -> Result<()> {
        self.skill_library.clear_overlay()
    }

    /// Publish the library at `commit` from the workspace's own Git object store. This
    /// works after a fetch even when the commit is only reachable from a remote-tracking
    /// ref, because a local clone carries the fetched objects, and it never mutates the
    /// live root.
    pub(crate) async fn publish_skill_library_git(
        &self,
        root: &Path,
        commit: &str,
        old_revision: Option<&str>,
    ) -> Result<SkillLibraryRefreshOutcome> {
        self.skill_library
            .retain_workspace_generation(root, old_revision)
            .await?;
        let source = SkillLibrarySource::Git {
            url: root.to_string_lossy().into_owned(),
        };
        self.skill_library
            .refresh(SkillLibraryRefresh {
                source,
                revision: commit.to_owned(),
                expected_digest: None,
            })
            .await
    }

    /// Publish an already-cloned staging tree (the upgrade case) as `commit`.
    pub(crate) async fn publish_skill_library_staging(
        &self,
        staging: &Path,
        commit: &str,
        old_root: &Path,
        old_revision: Option<&str>,
    ) -> Result<SkillLibraryRefreshOutcome> {
        self.skill_library
            .retain_workspace_generation(old_root, old_revision)
            .await?;
        let source = SkillLibrarySource::Directory {
            path: staging.to_path_buf(),
        };
        self.skill_library
            .refresh(SkillLibraryRefresh {
                source,
                revision: commit.to_owned(),
                expected_digest: None,
            })
            .await
    }

    #[cfg(test)]
    pub(crate) fn skill_library_current_revision(&self) -> Option<String> {
        self.skill_library.current_revision()
    }

    #[cfg(test)]
    pub(crate) fn skill_library_current_root(&self) -> Option<std::path::PathBuf> {
        self.skill_library.current_root()
    }

    pub(super) fn restore_overlay_or_clear(
        &self,
        restored: Result<()>,
        ctx: &str,
        err: crate::error::CoreError,
    ) -> crate::error::CoreError {
        match restored {
            Ok(()) => err,
            Err(re) => {
                let _ = self.clear_skill_library_overlay();
                crate::error::CoreError::Invalid(format!(
                    "{ctx}; overlay cleared ({err}; restore: {re})."
                ))
            }
        }
    }

    pub(super) async fn check_failed_update_merge(
        &self,
        root: &Path,
        rev: &str,
        target: &str,
        prior_matches: bool,
        err: &crate::error::CoreError,
    ) -> Option<crate::error::CoreError> {
        let actual = super::boundary::head(root).await.unwrap_or_default();
        if actual == target {
            return Some(crate::error::CoreError::Invalid(format!(
                "Library at {target}, but merge failed ({err})."
            )));
        }
        if actual == rev && prior_matches {
            return None;
        }
        let _ = self.clear_skill_library_overlay();
        Some(crate::error::CoreError::Invalid(format!(
            "Merge failed; overlay cleared at {actual} ({err})."
        )))
    }
}
