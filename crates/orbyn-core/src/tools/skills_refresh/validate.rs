//! Validation for a downloaded skill library tree before it is published.
//!
//! The library layout is the real one: `skills/catalog.json` is the manifest, every
//! listed skill has a `SKILL.md` with matching frontmatter, and every other regular
//! file inside that skill folder is a tracked reference file. A staged tree may contain
//! the library's host skill links (`.claude/skills/<name>`, ...) pointing inside
//! `skills/<name>`; any other link, any link that escapes, and any traversal or
//! malformed name refuses the whole tree. Per-file SHA-256 digests and a tree digest
//! cover the kept files, with bounded counts and sizes.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};
use crate::util::sha256_hex;

/// The manifest file written beside a published revision; never part of the tree digest.
pub(crate) const MANIFEST_NAME: &str = ".orbyn-skill-library.json";
pub(super) const MANIFEST_SCHEMA: u32 = 1;
pub(super) const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;

pub(super) const MAX_SKILLS: usize = 10_000;
pub(crate) const MAX_REFERENCED_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const MAX_SKILL_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const MAX_LIBRARY_FILES: usize = 20_000;
pub(crate) const MAX_LIBRARY_BYTES: u64 = 128 * 1024 * 1024;
pub(super) const MAX_TREE_ENTRIES: usize = 20_000;
const MAX_REVISION_BYTES: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct KeptFile {
    pub(super) path: String,
    pub(super) sha256: String,
    pub(super) bytes: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct ValidatedLibrary {
    pub(super) files: Vec<KeptFile>,
    pub(super) tree_digest: String,
    pub(super) skills: Vec<String>,
    pub(super) bytes: u64,
    pub(super) closure: super::closure::LibraryClosureReport,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Manifest {
    pub(super) schema_version: u32,
    pub(super) revision: String,
    pub(super) tree_digest: String,
    pub(super) skills: Vec<String>,
    pub(super) files: Vec<KeptFile>,
}

impl Manifest {
    /// A published revision must fit the same limit when reopened after restart.
    pub(super) fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|_| refused("the skill library manifest could not be written"))?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(refused("the skill library manifest exceeds its size limit"));
        }
        Ok(bytes)
    }
}

pub(super) fn refused(detail: impl AsRef<str>) -> CoreError {
    CoreError::Invalid(format!(
        "The skill library cannot be published: {}.",
        detail.as_ref()
    ))
}

/// A safe revision directory name: a commit hash or a dotted label, never a path.
pub(super) fn valid_revision(revision: &str) -> bool {
    !revision.is_empty()
        && revision.len() <= MAX_REVISION_BYTES
        && revision != "."
        && revision != ".."
        && revision
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// Recompute the tree digest from sorted path, content hash and byte count entries.
pub(super) fn tree_digest(files: &[KeptFile]) -> String {
    let mut sorted = files.to_vec();
    sorted.sort_by(|left, right| left.path.cmp(&right.path));
    let mut text = String::new();
    for file in sorted {
        text.push_str(&file.path);
        text.push('\0');
        text.push_str(&file.sha256);
        text.push('\0');
        text.push_str(&file.bytes.to_string());
        text.push('\n');
    }
    sha256_hex(text.as_bytes())
}

pub(super) fn read_bounded_regular(path: &Path, limit: u64, what: &str) -> Result<Vec<u8>> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|_| refused(format!("{what} is missing or unreadable")))?;
    if meta.file_type().is_symlink() {
        return Err(refused(format!("{what} is a symlink")));
    }
    if !meta.file_type().is_file() {
        return Err(refused(format!("{what} is not a regular file")));
    }
    if meta.len() > limit {
        return Err(refused(format!(
            "{what} is larger than the {limit}-byte cap"
        )));
    }
    let bytes = std::fs::read(path).map_err(|_| refused(format!("{what} is unreadable")))?;
    if bytes.len() as u64 > limit {
        return Err(refused(format!(
            "{what} is larger than the {limit}-byte cap"
        )));
    }
    Ok(bytes)
}

pub(crate) use super::closure::validate_library_closure;
pub(crate) use super::walk::validate_library_tree;

/// Validate a published revision directory and its manifest against each other.
pub(super) fn validate_published(
    root: &Path,
    revision: &str,
    expected_digest: Option<&str>,
) -> Result<(ValidatedLibrary, Manifest)> {
    let manifest_path = root.join(MANIFEST_NAME);
    let bytes = read_bounded_regular(&manifest_path, MAX_MANIFEST_BYTES, MANIFEST_NAME)?;
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|error| refused(format!("the published manifest is not valid: {error}")))?;
    if manifest.schema_version != MANIFEST_SCHEMA {
        return Err(refused("the published manifest has an unsupported schema"));
    }
    if manifest.revision != revision {
        return Err(refused("the published manifest names another revision"));
    }
    let validated = validate_library_tree(root)?;
    if validated.tree_digest != manifest.tree_digest {
        return Err(refused(
            "the published files do not match their manifest digest",
        ));
    }
    if validated.files != manifest.files || validated.skills != manifest.skills {
        return Err(refused("the published files do not match their manifest"));
    }
    if let Some(expected) = expected_digest
        && validated.tree_digest != expected
    {
        return Err(refused(
            "the published files do not match the pinned digest",
        ));
    }
    Ok((validated, manifest))
}

pub(super) fn expected_digest_ok(digest: &str) -> bool {
    digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
}
