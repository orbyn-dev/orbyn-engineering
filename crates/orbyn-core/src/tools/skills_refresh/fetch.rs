//! Fetchers for a pinned skill library revision: a local directory tree or a Git
//! commit. Both write into an empty staging folder owned by the refresh store; neither
//! publishes or reads the workspace's Git root.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;

use crate::error::{CoreError, Result};
use crate::project::workspace::remove_path_no_follow;
use crate::source_control::git::{git, text};

use super::SkillLibrarySource;
use super::validate::valid_revision;
use super::walk::{HOST_LINK_ROOTS, KEPT_ROOT_FILES, link_target_inside};

/// Top-level folders that are never part of a published library revision.
const SKIPPED_DIRS: &[&str] = &[".git", "repo", "node_modules", "target"];

#[async_trait]
pub(crate) trait SkillLibraryFetcher: Send + Sync {
    /// Stable identity of the source, used to deduplicate concurrent refreshes.
    fn source_key(&self) -> String;
    /// Whether the request's revision is valid for this source.
    fn validate_request(&self, revision: &str) -> Result<()>;
    /// Copy or download one pinned revision into the empty `staging` folder.
    async fn fetch(&self, revision: &str, staging: &Path) -> Result<()>;
}

pub(super) fn fetcher_for(source: &SkillLibrarySource) -> Arc<dyn SkillLibraryFetcher> {
    match source {
        SkillLibrarySource::Directory { path } => Arc::new(DirectoryFetcher { path: path.clone() }),
        SkillLibrarySource::Git { url } => Arc::new(GitFetcher { url: url.clone() }),
    }
}

fn fetch_error(message: impl AsRef<str>) -> CoreError {
    CoreError::Invalid(format!(
        "The skill library could not be fetched: {}.",
        message.as_ref()
    ))
}

pub(super) struct DirectoryFetcher {
    pub(super) path: PathBuf,
}

#[async_trait]
impl SkillLibraryFetcher for DirectoryFetcher {
    fn source_key(&self) -> String {
        let canonical = self
            .path
            .canonicalize()
            .unwrap_or_else(|_| self.path.clone());
        format!("directory:{}", canonical.display())
    }

    fn validate_request(&self, revision: &str) -> Result<()> {
        if valid_revision(revision) {
            Ok(())
        } else {
            Err(fetch_error(
                "the revision must be a safe label such as rev-1",
            ))
        }
    }

    async fn fetch(&self, _revision: &str, staging: &Path) -> Result<()> {
        if !self.path.is_dir() {
            return Err(fetch_error("the source folder does not exist"));
        }
        copy_tree(&self.path, staging, true)
    }
}

pub(super) struct GitFetcher {
    pub(super) url: String,
}

#[async_trait]
impl SkillLibraryFetcher for GitFetcher {
    fn source_key(&self) -> String {
        format!("git:{}", self.url.trim())
    }

    fn validate_request(&self, revision: &str) -> Result<()> {
        let url = self.url.trim();
        if url.is_empty()
            || url.starts_with('-')
            || url.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(fetch_error("the Git URL is not valid"));
        }
        let commit = matches!(revision.len(), 40 | 64)
            && revision.bytes().all(|byte| byte.is_ascii_hexdigit());
        if !commit {
            return Err(fetch_error(
                "a Git revision must be a pinned full commit hash",
            ));
        }
        Ok(())
    }

    async fn fetch(&self, revision: &str, staging: &Path) -> Result<()> {
        let parent = staging
            .parent()
            .ok_or_else(|| fetch_error("the staging folder has no parent"))?;
        let target = staging.to_string_lossy().into_owned();
        let url = self.url.trim();
        let clone = [
            "-c",
            "core.symlinks=true",
            "clone",
            "--quiet",
            "--no-checkout",
            "--",
            url,
            &target,
        ];
        git(parent, &clone)
            .await
            .map_err(|e| fetch_error(e.public_message()))?;
        git(
            staging,
            &[
                "-c",
                "core.symlinks=true",
                // The digest covers exact bytes. Keep the runner's line-ending defaults
                // out of staging while honoring explicit eol attributes in the commit.
                "-c",
                "core.autocrlf=false",
                "-c",
                "core.eol=lf",
                "checkout",
                "--quiet",
                "--detach",
                revision,
            ],
        )
        .await
        .map_err(|e| fetch_error(e.public_message()))?;
        let head = git(staging, &["rev-parse", "HEAD"])
            .await
            .map_err(|error| fetch_error(error.public_message()))?;
        if text(&head).trim() != revision {
            return Err(fetch_error(
                "the checked out commit is not the pinned revision",
            ));
        }
        // The published revision is a plain tree; the staging clone's Git metadata is not
        // part of it and must never be copied into the cache.
        remove_path_no_follow(&staging.join(".git")).map_err(|error| {
            fetch_error(format!(
                "the fetched Git metadata could not be removed: {error}"
            ))
        })?;
        Ok(())
    }
}

/// Copy a source tree into staging, never following symlinks. Symlinks are recreated so
/// validation can decide whether they are allowed host links or a refusal. Only the
/// folders outside a published library revision are skipped, at the source root.
pub(super) fn copy_tree(source: &Path, into: &Path, at_root: bool) -> Result<()> {
    std::fs::create_dir_all(into)
        .map_err(|_| fetch_error(format!("{} could not be created", into.display())))?;
    let entries =
        std::fs::read_dir(source).map_err(|_| fetch_error("a source folder could not be read"))?;
    let mut entries: Vec<_> = entries
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| fetch_error("a source folder could not be read"))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| fetch_error("the source holds a non-UTF-8 name"))?;
        if at_root && SKIPPED_DIRS.contains(&name) {
            continue;
        }
        let from = entry.path();
        let to = into.join(name);
        let meta = std::fs::symlink_metadata(&from)
            .map_err(|_| fetch_error(format!("{} could not be read", from.display())))?;
        let kind = meta.file_type();
        if kind.is_symlink() {
            let target = std::fs::read_link(&from)
                .map_err(|_| fetch_error(format!("{} could not be read", from.display())))?;
            make_link(&target, &to)?;
        } else if kind.is_dir() {
            std::fs::create_dir_all(&to)
                .map_err(|_| fetch_error(format!("{} could not be created", to.display())))?;
            copy_tree(&from, &to, false)?;
        } else if kind.is_file() {
            std::fs::copy(&from, &to)
                .map_err(|_| fetch_error(format!("{} could not be copied", to.display())))?;
        } else {
            return Err(fetch_error(format!(
                "{} is not a file, folder or symlink",
                from.display()
            )));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn make_link(target: &Path, at: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, at)
        .map_err(|_| fetch_error(format!("{} could not be linked", at.display())))
}

#[cfg(windows)]
fn make_link(target: &Path, at: &Path) -> Result<()> {
    // Windows links need to know whether the target is a folder; validation refuses any
    // link that is not one of the library's allowed host skill links.
    let looks_dir = target.components().count() > 1;
    let result = if looks_dir {
        std::os::windows::fs::symlink_dir(target, at)
    } else {
        std::os::windows::fs::symlink_file(target, at)
    };
    result.map_err(|_| fetch_error(format!("{} could not be linked", at.display())))
}

/// Copy only `KEPT_ROOT_FILES`, regular files under `skills/`, and allowed host skill
/// links into a retained generation-0 directory, skipping caches, sockets, and bad links.
pub(super) fn copy_retained_library(source: &Path, into: &Path) -> Result<()> {
    let io_err = |e: std::io::Error| fetch_error(e.to_string());
    std::fs::create_dir_all(into).map_err(io_err)?;
    for name in KEPT_ROOT_FILES {
        let from = source.join(name);
        if std::fs::symlink_metadata(&from).is_ok_and(|m| m.file_type().is_file()) {
            std::fs::copy(&from, into.join(name)).map_err(io_err)?;
        }
    }
    if std::fs::symlink_metadata(source.join("skills")).is_ok_and(|m| m.file_type().is_dir()) {
        copy_retained_skills(&source.join("skills"), &into.join("skills"))?;
    }
    for host_root in HOST_LINK_ROOTS {
        let src_dir = source.join(host_root);
        if !std::fs::symlink_metadata(&src_dir).is_ok_and(|m| m.file_type().is_dir()) {
            continue;
        }
        let dst_dir = into.join(host_root);
        for entry in std::fs::read_dir(&src_dir).into_iter().flatten().flatten() {
            let from = entry.path();
            let (Some(name), Ok(meta), Ok(target)) = (
                entry.file_name().to_str().map(str::to_owned),
                std::fs::symlink_metadata(&from),
                std::fs::read_link(&from),
            ) else {
                continue;
            };
            if !meta.file_type().is_symlink()
                || link_target_inside(source, &from, &target)
                    != Some(source.join("skills").join(&name))
                || !into.join("skills").join(&name).is_dir()
            {
                continue;
            }
            std::fs::create_dir_all(&dst_dir).map_err(io_err)?;
            make_link(&target, &dst_dir.join(name))?;
        }
    }
    Ok(())
}

fn copy_retained_skills(source: &Path, into: &Path) -> Result<()> {
    let io_err = |e: std::io::Error| fetch_error(e.to_string());
    std::fs::create_dir_all(into).map_err(io_err)?;
    for entry in std::fs::read_dir(source).map_err(io_err)?.flatten() {
        let (from, to) = (entry.path(), into.join(entry.file_name()));
        let Ok(meta) = std::fs::symlink_metadata(&from) else {
            continue;
        };
        if meta.file_type().is_dir() {
            copy_retained_skills(&from, &to)?;
        } else if meta.file_type().is_file() {
            std::fs::copy(&from, &to).map_err(io_err)?;
        }
    }
    Ok(())
}
