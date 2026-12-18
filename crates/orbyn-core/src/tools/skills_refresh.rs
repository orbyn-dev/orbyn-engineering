//! Revisioned skill library refresh: fetch a pinned library revision into staging, validate
//! the whole skill directory (manifest, SKILL.md, reference files, hashes, caps, links),
//! deduplicate concurrent refreshes of the same revision, publish it atomically as an
//! immutable revision, and recover stale stages. The workspace Git root and `repo/` are
//! never touched; `SkillService` reads the current published revision when one exists and
//! falls back to the workspace root otherwise.

mod closure;
mod fetch;
mod store;
mod store_cache;
mod types;
mod validate;
mod walk;

#[cfg(test)]
mod pin_tests;
#[cfg(test)]
mod prune_tests;
#[cfg(test)]
mod tests;

use std::path::Path;

use crate::error::Result;

pub use closure::{ClosureDiagnostic, LibraryClosureReport, OptionalAssetKind};
pub(crate) use closure::{LibraryClosureInspection, inspect_skill_closure};
pub use store::SkillLibraryStore;
pub use types::{
    LIBRARY_CACHE_DIR, SkillLibraryCurrent, SkillLibraryRefresh, SkillLibraryRefreshOutcome,
    SkillLibrarySource,
};
pub(crate) use validate::{
    MAX_LIBRARY_BYTES, MAX_LIBRARY_FILES, MAX_REFERENCED_BYTES, MAX_SKILL_BYTES,
    validate_library_tree,
};

/// Validate a local directory as a skill library and return its content tree digest, for
/// callers that pin a digest before refreshing. Reads no network and publishes nothing.
pub fn skill_library_digest(root: &Path) -> Result<String> {
    Ok(validate_library_tree(root)?.tree_digest)
}

/// Validate a local directory's mandatory vs optional skill asset closure without publishing.
pub fn skill_library_closure(root: &Path) -> Result<LibraryClosureReport> {
    Ok(validate_library_tree(root)?.closure)
}

/// The kept-file manifest of a validated library tree, for inspection and tests.
pub fn skill_library_files(root: &Path) -> Result<Vec<(String, String, u64)>> {
    Ok(validate_library_tree(root)?
        .files
        .into_iter()
        .map(|file| (file.path, file.sha256, file.bytes))
        .collect())
}
