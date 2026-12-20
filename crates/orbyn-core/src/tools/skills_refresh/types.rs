//! Public request/outcome types and persisted cache shapes for skill library refresh.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::validate::ValidatedLibrary;

pub const LIBRARY_CACHE_DIR: &str = "skill-library";
pub(crate) const REVISIONS_DIR: &str = "revisions";
pub(crate) const RETAINED_DIR: &str = "retained";
pub(crate) const CURRENT_FILE: &str = "current.json";
pub(crate) const STAGING_PREFIX: &str = ".staging-";
pub(crate) const CURRENT_TMP_PREFIX: &str = "current.json.tmp-";
/// Published revisions kept beyond the current one, newest first. Pinned generations
/// and the retained generation-0 copy are kept in addition to this small recent set.
pub(crate) const RECENT_REVISIONS: usize = 3;

/// Where a pinned library revision is fetched from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillLibrarySource {
    /// A local directory tree (a mirror, fixture or already-fetched library).
    Directory { path: PathBuf },
    /// A Git repository cloned at the pinned full commit hash.
    Git { url: String },
}

/// One requested refresh: a source, a pinned revision and an optional pinned content
/// digest. The digest is the tree digest `validate_library_tree` computes over the kept
/// files; a mismatch publishes nothing.
#[derive(Clone, Debug)]
pub struct SkillLibraryRefresh {
    pub source: SkillLibrarySource,
    pub revision: String,
    pub expected_digest: Option<String>,
}

impl SkillLibraryRefresh {
    pub fn directory(path: impl AsRef<std::path::Path>, revision: impl AsRef<str>) -> Self {
        Self {
            source: SkillLibrarySource::Directory {
                path: path.as_ref().to_path_buf(),
            },
            revision: revision.as_ref().to_owned(),
            expected_digest: None,
        }
    }

    pub fn git(url: impl Into<String>, revision: impl AsRef<str>) -> Self {
        Self {
            source: SkillLibrarySource::Git { url: url.into() },
            revision: revision.as_ref().to_owned(),
            expected_digest: None,
        }
    }

    pub fn with_expected_digest(mut self, digest: impl AsRef<str>) -> Self {
        self.expected_digest = Some(digest.as_ref().to_owned());
        self
    }
}

/// What a refresh published or reused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SkillLibraryRefreshOutcome {
    pub revision: String,
    pub tree_digest: String,
    /// The in-process revision generation new assignments pin to.
    pub generation: u64,
    /// True when this call performed the publication; shared callers receive the same
    /// outcome as the one that fetched, and a reused revision is false.
    pub published: bool,
    pub reused: bool,
    pub skills: Vec<String>,
    pub files: usize,
    pub bytes: u64,
}

/// The currently published revision root and its identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillLibraryCurrent {
    pub revision: String,
    pub tree_digest: String,
    pub root: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct PersistedCurrent {
    pub(super) revision: String,
    pub(super) tree_digest: String,
    /// Directory under `revisions/` when a rebuilt revision lives at a fresh path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) root: Option<String>,
    /// Recently published revision directories, newest first, bounded by `RECENT_REVISIONS`.
    #[serde(default)]
    pub(super) recent: Vec<String>,
}

/// The overlay state just before a publication, so a failed root move can put the
/// previous pointer and generation mappings back instead of clearing them.
#[derive(Clone, Debug)]
pub(crate) struct OverlayCheckpoint {
    pub(crate) generation: u64,
    pub(crate) current: Option<SkillLibraryCurrent>,
    pub(crate) recent: Vec<String>,
    pub(crate) previous_roots: BTreeMap<u64, PathBuf>,
    pub(crate) previous_revisions: BTreeMap<u64, String>,
}

pub(super) fn outcome(
    revision: &str,
    validated: &ValidatedLibrary,
    generation: u64,
    published: bool,
    reused: bool,
) -> SkillLibraryRefreshOutcome {
    SkillLibraryRefreshOutcome {
        revision: revision.to_owned(),
        tree_digest: validated.tree_digest.clone(),
        generation,
        published,
        reused,
        skills: validated.skills.clone(),
        files: validated.files.len(),
        bytes: validated.bytes,
    }
}
