use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use orbyn_util::error::{CoreError, Result};
use orbyn_util::util::canonicalize;

use super::{
    RegisteredWorktree, git_hardened, git_hardened_output_capped, text, valid_purpose,
    worktree_path, worktree_records_hardened, worktree_root,
};

fn refused() -> CoreError {
    CoreError::Git("The missing checkout no longer matches its registration or branch.".into())
}

fn exact(path: &Path) -> Result<()> {
    if canonicalize(path)? != path || fs::symlink_metadata(path)?.is_symlink() {
        return Err(refused());
    }
    Ok(())
}

fn path_text(path: &Path) -> Result<&str> {
    path.to_str()
        .filter(|s| !s.contains(['\n', '\r']))
        .ok_or_else(refused)
}

// Use the original registration, including its index. Never drop an entry to
// free a branch or guess the administrative directory from the purpose.
fn registration(repo: &Path, destination: &Path, branch: &str) -> Result<PathBuf> {
    let common = repo.join(".git");
    let entries = common.join("worktrees");
    exact(&common)?;
    exact(&entries)?;
    for entry in fs::read_dir(entries)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let admin = entry.path();
        exact(&admin)?;
        let link = admin.join("gitdir");
        exact(&link)?;
        let target = fs::read_to_string(link)?;
        if Path::new(target.trim_end_matches(['\r', '\n'])) != destination.join(".git") {
            continue;
        }
        for name in ["commondir", "HEAD", "index"] {
            exact(&admin.join(name))?;
        }
        if fs::read_to_string(admin.join("commondir"))?.trim_end() != "../.."
            || fs::read_to_string(admin.join("HEAD"))?.trim_end()
                != format!("ref: refs/heads/{branch}")
        {
            return Err(refused());
        }
        return Ok(admin);
    }
    Err(refused())
}

async fn inspect(
    repo: &Path,
    destination: &Path,
    branch: &str,
) -> Result<(RegisteredWorktree, PathBuf)> {
    let purpose = destination
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(refused)?;
    if !valid_purpose(purpose)
        || worktree_path(repo, purpose)?.as_os_str() != destination.as_os_str()
        || !matches!(fs::symlink_metadata(destination), Err(e) if e.kind() == ErrorKind::NotFound)
        || branch.starts_with('-')
    {
        return Err(refused());
    }
    exact(repo)?;
    exact(&worktree_root(repo)?)?;
    let admin = registration(repo, destination, branch)?;
    // Refuse lazy fetching, redirected checkout roots and per-worktree config.
    let unsafe_config =
        r"^(extensions\.(partialclone|worktreeconfig)|remote\..*\.promisor|core\.worktree)$";
    let (status, _) = git_hardened_output_capped(
        repo,
        &["config", "--name-only", "--get-regexp", unsafe_config],
        4096,
    )
    .await?;
    if status.code() != Some(1) {
        return Err(refused());
    }
    let records = worktree_records_hardened(repo).await?;
    let primary = records.first().ok_or_else(refused)?;
    if primary.bare || primary.path != repo {
        return Err(refused());
    }
    let mut owners = records
        .iter()
        .filter(|r| r.path == destination || r.branch.as_deref() == Some(branch));
    let owner = owners.next().ok_or_else(refused)?;
    if owners.next().is_some()
        || owner.path != destination
        || owner.branch.as_deref() != Some(branch)
        || !owner.prunable
        || owner.locked
        || owner.bare
        || owner.detached
    {
        return Err(refused());
    }
    let reference = format!("refs/heads/{branch}");
    git_hardened(repo, &["check-ref-format", &reference]).await?;
    let commit = format!("{reference}^{{commit}}");
    let revision = text(&git_hardened(repo, &["rev-parse", "--verify", &commit]).await?);
    if revision != owner.revision {
        return Err(refused());
    }
    Ok((
        RegisteredWorktree {
            path: destination.to_owned(),
            branch: Some(branch.to_owned()),
            revision,
        },
        admin,
    ))
}

async fn verify_index(repo: &Path, admin: &Path, revision: &str) -> Result<()> {
    // Do not discard staged changes or silently recreate a sparse checkout.
    let dir = format!("--git-dir={}", path_text(admin)?);
    let tree = format!("--work-tree={}", path_text(repo)?);
    let diff = [
        dir.as_str(),
        tree.as_str(),
        "diff-index",
        "--cached",
        "--quiet",
        "--no-ext-diff",
        revision,
        "--",
    ];
    git_hardened(repo, &diff).await?;
    let files = git_hardened(repo, &[&dir, &tree, "ls-files", "-t", "-z"]).await?;
    if files
        .split(|b| *b == 0)
        .any(|f| !f.is_empty() && !f.starts_with(b"H "))
    {
        return Err(refused());
    }
    Ok(())
}

// Git writers acquire this same name before replacing the retained index.
// A marker keeps cleanup from removing a replacement lock after interruption.
struct IndexLock {
    path: PathBuf,
    marker: String,
}

impl IndexLock {
    fn acquire(admin: &Path) -> Result<Self> {
        let path = admin.join("index.lock");
        let mut file = fs::File::create_new(&path)?;
        let lock = Self {
            path,
            marker: orbyn_util::util::new_id(),
        };
        file.write_all(lock.marker.as_bytes())?;
        Ok(lock)
    }

    fn owned(&self) -> bool {
        fs::symlink_metadata(&self.path)
            .is_ok_and(|m| m.is_file() && m.len() == self.marker.len() as u64)
            && fs::read_to_string(&self.path).is_ok_and(|content| content == self.marker)
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        if self.owned() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Read-only. Only committed contents can be recovered from the saved branch.
pub async fn preview_missing_worktree(
    repo: &Path,
    destination: &Path,
    branch: &str,
) -> Result<RegisteredWorktree> {
    let (preview, admin) = inspect(repo, destination, branch).await?;
    if !matches!(fs::symlink_metadata(admin.join("index.lock")), Err(e) if e.kind() == ErrorKind::NotFound)
    {
        return Err(refused());
    }
    verify_index(repo, &admin, &preview.revision).await?;
    Ok(preview)
}

/// Revalidate the preview, reserve the destination exclusively, and reuse Git's
/// existing registration. Never overwrite an occupied path, prune, or run setup.
pub async fn restore_missing_worktree(
    repo: &Path,
    preview: &RegisteredWorktree,
) -> Result<RegisteredWorktree> {
    let branch = preview.branch.as_deref().ok_or_else(refused)?;
    let path = &preview.path;
    let (current, admin) = inspect(repo, path, branch).await?;
    if current != *preview {
        return Err(refused());
    }
    let lock = IndexLock::acquire(&admin)?;
    verify_index(repo, &admin, &preview.revision).await?;
    exact(&worktree_root(repo)?)?;
    fs::create_dir(path)?;
    let result = async {
        exact(path)?;
        let admin_path = path_text(&admin)?;
        let dir = format!("--git-dir={admin_path}");
        let tree = format!("--work-tree={}", path_text(path)?);
        git_hardened(repo, &[&dir, &tree, "checkout-index", "--all"]).await?;
        verify_index(repo, &admin, &preview.revision).await?;
        if !lock.owned() {
            return Err(refused());
        }
        exact(path)?;
        let mut link = fs::File::create_new(path.join(".git"))?;
        writeln!(link, "gitdir: {admin_path}")?;
        drop(link);
        let records = worktree_records_hardened(repo).await?;
        let mut owners = records
            .iter()
            .filter(|r| r.branch.as_deref() == Some(branch));
        let owner = owners.next().ok_or_else(refused)?;
        if owners.next().is_some()
            || owner.path != *path
            || owner.prunable
            || owner.locked
            || owner.revision != preview.revision
            || text(&git_hardened(path, &["symbolic-ref", "HEAD"]).await?)
                != format!("refs/heads/{branch}")
            || text(&git_hardened(path, &["rev-parse", "--verify", "HEAD"]).await?)
                != preview.revision
        {
            return Err(refused());
        }
        Ok(current)
    }
    .await;
    result.map_err(|_: CoreError| CoreError::Git(
        "Restore could not be verified. Inspect the destination and move any partial folder aside before previewing again.".into(),
    ))
}
