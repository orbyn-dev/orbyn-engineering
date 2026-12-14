use std::path::{Path, PathBuf};

use super::{CLONE_SYMLINKS, LINK_ROOTS, REPAIR_CHUNK_SIZE, refused};
use crate::error::{CoreError, Result};
use crate::source_control::git::{git, git_raw, text};
use crate::util::canonicalize;

/// Removes a file, symlink, or directory tree without EVER following symlinks.
/// If `path` or any descendant is a symlink, only the symlink itself is unlinked;
/// its target is never inspected, traversed, or modified.
pub(crate) fn remove_path_no_follow(path: &Path) -> std::io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let kind = meta.file_type();
    if kind.is_symlink() {
        return unlink_symlink(path);
    }
    if kind.is_dir() {
        for entry in std::fs::read_dir(path)? {
            let entry = entry?;
            remove_path_no_follow(&entry.path())?;
        }
        return match std::fs::remove_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
    }
    remove_regular_file(path)
}

fn unlink_symlink(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        #[cfg(windows)]
        Err(_) => match std::fs::remove_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        },
        #[cfg(not(windows))]
        Err(error) => Err(error),
    }
}

fn remove_regular_file(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        #[cfg(windows)]
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            if let Ok(meta) = std::fs::symlink_metadata(path) {
                let mut perms = meta.permissions();
                if perms.readonly() {
                    // Clearing the read-only attribute widens write access, which clippy warns
                    // about. The attribute is what refuses the delete where the platform has no
                    // ignore-readonly disposition: on exFAT `fs::remove_file` returns
                    // PermissionDenied for a read-only file, and clearing the attribute lets the
                    // retry below remove it (measured on 1.99.1). NTFS is handled by
                    // `fs::remove_file` itself from rustc 1.86 (this crate's floor is 1.90);
                    // 1.85 and earlier refused even there. A sharing violation is Uncategorized
                    // and does not match the guard. The wider mode outlives the call only when
                    // the delete below fails, on the file the caller asked to remove.
                    #[allow(clippy::permissions_set_readonly_false)]
                    perms.set_readonly(false);
                    let _ = std::fs::set_permissions(path, perms);
                }
            }
            match std::fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(err) => Err(err),
            }
        }
        Err(error) => Err(error),
    }
}

/// Refuses a path with a symlink anywhere along it.
pub fn real_path(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Err(refused("Use an absolute path."));
    }
    let mut walked = PathBuf::new();
    for part in path.components() {
        walked.push(part);
        if std::fs::symlink_metadata(&walked).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(refused(format!(
                "{} is a symlink, which is not supported here.",
                walked.display()
            )));
        }
    }
    canonicalize(path).map_err(|_| refused(format!("{} does not exist.", path.display())))
}

pub(super) async fn is_ignored(root: &Path, relative: &str) -> Result<bool> {
    let output = git_raw(
        root,
        &["check-ignore", "--no-index", "--quiet", "--", relative],
    )
    .await?;
    Ok(output.status.success())
}

pub(super) async fn top_level(path: &Path) -> Result<PathBuf> {
    let root = git(path, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|_| refused(format!("{} is not a Git checkout.", path.display())))?;
    canonicalize(Path::new(&text(&root))).map_err(Into::into)
}

/// The library boundary: a real Git root with its catalog, policy and an ignored,
/// untracked `repo/`.
pub async fn validate_library(path: &Path) -> Result<PathBuf> {
    let root = real_path(path)?;
    if top_level(&root).await? != root {
        return Err(refused("Choose the library's Git root."));
    }
    if !root.join("skills/catalog.json").is_file() || !root.join("AGENTS.md").is_file() {
        return Err(refused("That folder is not a complete skills library."));
    }
    let repo = root.join("repo");
    if let Ok(meta) = std::fs::symlink_metadata(&repo)
        && !meta.is_dir()
    {
        return Err(refused("repo/ must be a real directory."));
    }
    if !git(&root, &["ls-files", "-z", "--", "repo"])
        .await?
        .is_empty()
    {
        return Err(refused("The library must not track anything under repo/."));
    }
    if !is_ignored(&root, "repo/__workspace_probe__/file").await? {
        return Err(refused("The library must ignore repo/."));
    }
    Ok(root)
}

/// A project folder and whether Git tracks it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectRoot {
    pub path: PathBuf,
    pub is_git: bool,
}

/// Refuses the library, anything inside it and anything containing it. `repo/` is
/// the one exception: its children are independent repositories, not the library.
pub fn guard_library(root: &Path, candidate: &Path) -> Result<()> {
    if root.starts_with(candidate) {
        return Err(refused(
            "This is the skills library, or a folder containing it.",
        ));
    }
    let repo = root.join("repo");
    let nested = candidate.starts_with(&repo) && candidate != repo;
    if candidate.starts_with(root) && !nested {
        return Err(refused("This folder is inside the skills library."));
    }
    Ok(())
}

/// The nested layout's rules, for a folder under `repo/`: its own Git root, with
/// its Git data inside `repo/`, and hidden from the library by its ignore rules.
pub(super) async fn check_nested(root: &Path, target: &Path) -> Result<()> {
    let repo = root.join("repo");
    if top_level(target).await? != target {
        return Err(refused("Choose the project's Git root."));
    }
    let common = git(
        target,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    let common = canonicalize(Path::new(&text(&common)))?;
    if !common.starts_with(&repo) {
        return Err(refused(
            "This checkout's Git data is outside the workspace.",
        ));
    }
    let relative = target
        .strip_prefix(root)
        .map_err(|error| CoreError::Internal(error.to_string()))?
        .to_string_lossy()
        .replace('\\', "/");
    if !is_ignored(root, &relative).await? {
        return Err(refused("The library's ignore rules expose this checkout."));
    }
    Ok(())
}

/// Resolves a folder to register in place, retaining its real selected path.
/// Both the path and its enclosing Git root
/// must clear the library, and so must a linked worktree's primary clone. Only Git
/// metadata is read, so no project code runs.
pub async fn resolve_project(root: &Path, path: &Path) -> Result<ProjectRoot> {
    if !path.is_absolute() {
        return Err(refused("Use an absolute path."));
    }
    let real =
        canonicalize(path).map_err(|_| refused(format!("{} does not exist.", path.display())))?;
    if !real.is_dir() {
        return Err(refused(format!("{} is not a folder.", real.display())));
    }
    guard_library(root, &real)?;
    let Ok(top) = top_level(&real).await else {
        return Ok(ProjectRoot {
            path: real,
            is_git: false,
        });
    };
    guard_library(root, &top)?;
    let common = git(
        &top,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    let primary = canonicalize(Path::new(&text(&common)))?
        .parent()
        .map(Path::to_path_buf);
    if primary.as_deref() == Some(root) {
        return Err(refused("This is a worktree of the skills library."));
    }
    if top.starts_with(root) {
        check_nested(root, &top).await?;
    }
    Ok(ProjectRoot {
        path: real,
        is_git: true,
    })
}

/// A thread's checkout, checked again before each run because a folder can change
/// between runs. Returns its real path.
pub async fn check_target(root: &Path, target: &Path) -> Result<PathBuf> {
    let real = canonicalize(target)
        .map_err(|_| refused(format!("{} does not exist.", target.display())))?;
    resolve_project(root, &real).await?;
    Ok(real)
}

/// True when every skill entry under the host link roots is a real link. Windows
/// without Developer Mode leaves plain text files instead.
pub fn native_skills_available(root: &Path) -> bool {
    LINK_ROOTS.iter().all(|links| {
        let Ok(entries) = std::fs::read_dir(root.join(links)) else {
            return false;
        };
        let mut seen = false;
        for entry in entries.flatten() {
            seen = true;
            let is_link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
            if !is_link || !entry.path().join("SKILL.md").is_file() {
                return false;
            }
        }
        seen
    })
}

pub(super) async fn head(root: &Path) -> Result<String> {
    Ok(text(&git(root, &["rev-parse", "HEAD"]).await?))
}

pub(super) async fn dirty_files(root: &Path) -> Result<Vec<String>> {
    let status = git(root, &["status", "--porcelain"]).await?;
    Ok(String::from_utf8_lossy(&status)
        .lines()
        .map(str::to_owned)
        .collect())
}

/// True when `path` is a tracked skill link under a dot-prefixed host directory
/// such as `.agents/skills/architect`, `.claude/skills/how`, `.junie/skills/tdd`,
/// or `.kiro/skills/plan`.
pub(super) fn is_skill_link_path(path: &str) -> bool {
    let mut parts = path.split('/');
    let Some(host) = parts.next() else {
        return false;
    };
    if !host.starts_with('.') || host == "." || host == ".." || host == ".git" {
        return false;
    }
    if parts.next() != Some("skills") {
        return false;
    }
    let mut has_tail = false;
    for part in parts {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
        has_tail = true;
    }
    has_tail
}

/// Restores tracked `120000` skill symlinks that are missing from the working tree
/// (`" D"` in `git status --porcelain -z`) in a managed library checkout.
///
/// Real user edits (modified files, untracked files, staged deletions, plain files
/// replacing symlinks on Windows without Developer Mode, or deleted non-symlink files)
/// are never touched.
pub(super) async fn repair_missing_skill_links(root: &Path) -> Result<usize> {
    if !root.join(".git").exists() {
        return Ok(0);
    }
    let status = git(root, &["status", "--porcelain", "-z"]).await?;
    let mut candidates = Vec::new();
    let mut entries = status.split(|&b| b == 0);
    while let Some(entry) = entries.next() {
        if entry.len() < 4 || entry[2] != b' ' {
            continue;
        }
        let x = entry[0];
        let y = entry[1];
        if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
            // Porcelain v1 `-z` emits a second NUL-terminated original path for renames/copies.
            let _ = entries.next();
        }
        if x == b' '
            && y == b'D'
            && let Ok(path) = std::str::from_utf8(&entry[3..])
            && is_skill_link_path(path)
        {
            candidates.push(path.to_owned());
        }
    }
    if candidates.is_empty() {
        return Ok(0);
    }

    let candidate_set: std::collections::HashSet<&str> =
        candidates.iter().map(String::as_str).collect();
    let mut verified = Vec::new();
    for chunk in candidates.chunks(REPAIR_CHUNK_SIZE) {
        let mut args = Vec::with_capacity(6 + chunk.len());
        args.extend(["--literal-pathspecs", "ls-tree", "-r", "-z", "HEAD", "--"]);
        args.extend(chunk.iter().map(String::as_str));
        let tree = git(root, &args).await?;
        for entry in tree.split(|&b| b == 0) {
            if entry.is_empty() {
                continue;
            }
            let Some(tab) = entry.iter().position(|&b| b == b'\t') else {
                continue;
            };
            let meta = &entry[..tab];
            let path_bytes = &entry[tab + 1..];
            if meta.starts_with(b"120000 ")
                && let Ok(path) = std::str::from_utf8(path_bytes)
                && candidate_set.contains(path)
            {
                verified.push(path.to_owned());
            }
        }
    }
    if verified.is_empty() {
        return Ok(0);
    }

    if cfg!(unix)
        && let Err(error) = git(root, &["config", "--local", "core.symlinks", "true"]).await
    {
        tracing::warn!(
            root = %root.display(),
            error = %error,
            "could not persist core.symlinks=true before repairing skill links"
        );
    }
    for chunk in verified.chunks(REPAIR_CHUNK_SIZE) {
        let mut args = Vec::with_capacity(7 + chunk.len());
        args.push("--literal-pathspecs");
        if cfg!(unix) {
            args.extend(["-c", CLONE_SYMLINKS]);
        }
        args.extend(["checkout", "HEAD", "--"]);
        args.extend(chunk.iter().map(String::as_str));
        git(root, &args).await?;
    }
    tracing::info!(
        root = %root.display(),
        restored = verified.len(),
        "repaired missing tracked skill symlinks in managed library"
    );
    Ok(verified.len())
}
