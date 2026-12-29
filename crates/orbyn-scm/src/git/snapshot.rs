use std::path::Path;

use orbyn_contracts::{CommitInfo, FileDiff};

use super::diff_parse::{
    diff_between_totals as range_totals, git_untracked_diff, patch_chunk_is_for, split_git_patch,
    tracked_diff, untracked_diff, untracked_diff_attributes,
};
use super::exec::{
    BYTE_EXACT, EMPTY_TREE, SAFE_CONFIG, checkout_root, command, git, git_raw, no_attributes, text,
};
use orbyn_util::error::{CoreError, Result};

/// Refs and index entries only: a snapshot leaves the real index and every working
/// file alone. Ignored files are not captured.
pub async fn snapshot(cwd: &Path, reference: Option<&str>, index: &Path) -> Result<String> {
    let index_text = index.to_string_lossy().into_owned();
    let attributes = no_attributes(cwd).await?;
    let with_index = |args: Vec<String>| {
        let index_text = index_text.clone();
        let attributes = attributes.clone();
        let cwd = cwd.to_path_buf();
        async move {
            let mut command = command(&cwd);
            command
                .args(SAFE_CONFIG)
                .args(BYTE_EXACT)
                .args(["-c", "user.name=Orbyn", "-c", "user.email=orbyn@localhost"])
                .args(&args)
                .env("GIT_INDEX_FILE", &index_text)
                .env("GIT_ATTR_SOURCE", &attributes);
            let output = command
                .output()
                .await
                .map_err(|error| CoreError::Git(format!("Could not run git: {error}")))?;
            if !output.status.success() {
                return Err(CoreError::Git(text(&output.stderr)));
            }
            Ok(text(&output.stdout))
        }
    };
    let _ = std::fs::remove_file(index);
    let head = git(cwd, &["rev-parse", "--verify", "-q", "HEAD"])
        .await
        .ok();
    if let Some(head) = &head {
        with_index(vec!["read-tree".into(), text(head)]).await?;
    }
    // A selected ignored directory can still contain tracked files. Preserve
    // those without forcing ignored additions into its checkpoint.
    let ignored = git_raw(cwd, &["check-ignore", "--no-index", "-q", "."]).await?;
    let stage = match ignored.status.code() {
        Some(0) => "-u",
        Some(1) => "-A",
        _ => return Err(CoreError::Git(text(&ignored.stderr))),
    };
    with_index(vec!["add".into(), stage.into(), "--".into(), ".".into()]).await?;
    let tree = with_index(vec!["write-tree".into()]).await?;
    let mut commit = vec![
        "commit-tree".to_owned(),
        tree,
        "-m".into(),
        "checkpoint".into(),
    ];
    if let Some(head) = &head {
        commit.extend(["-p".to_owned(), text(head)]);
    }
    let sha = with_index(commit).await?;
    let _ = std::fs::remove_file(index);
    if let Some(reference) = reference {
        git(cwd, &["update-ref", reference, &sha]).await?;
    }
    Ok(sha)
}

/// Whether two snapshots hold the same files. Each take records the moment it was made, so only the trees compare.
pub async fn same_tree(cwd: &Path, one: &str, other: &str) -> Result<bool> {
    let mut trees = Vec::new();
    for revision in [one, other] {
        let wanted = format!("{revision}^{{tree}}");
        trees.push(text(
            &git(cwd, &["rev-parse", "--verify", "-q", &wanted]).await?,
        ));
    }
    Ok(trees[0] == trees[1])
}

/// What changed between two commits.
pub async fn diff_between(cwd: &Path, from: &str, to: &str) -> Result<Vec<FileDiff>> {
    tracked_diff(cwd, &[from, to]).await
}

/// Lines added, lines removed and files changed between two commits, without building patches.
pub async fn diff_between_totals(cwd: &Path, from: &str, to: &str) -> Result<(u32, u32, u32)> {
    range_totals(cwd, &[from, to]).await
}

/// The changes one commit made.
pub async fn commit_diff(cwd: &Path, sha: &str) -> Result<Vec<FileDiff>> {
    if !is_revision(sha) {
        return Err(CoreError::Invalid("That is not a commit.".into()));
    }
    let parent = format!("{sha}^");
    let base = match git(cwd, &["rev-parse", "--verify", "-q", &parent]).await {
        Ok(found) => text(&found),
        Err(_) => EMPTY_TREE.to_owned(),
    };
    diff_between(cwd, &base, sha).await
}

/// Everything since this branch left `base`, untracked work included.
pub async fn branch_diff(cwd: &Path, base: &str) -> Result<Vec<FileDiff>> {
    if base.starts_with('-') || base.is_empty() {
        return Err(CoreError::Invalid("That is not a branch.".into()));
    }
    let shared = text(&git(cwd, &["merge-base", base, "HEAD"]).await?);
    diff(cwd, Some(&shared)).await
}

pub fn is_revision(text: &str) -> bool {
    (7..=64).contains(&text.len()) && text.chars().all(|c| c.is_ascii_hexdigit())
}

pub async fn recent_commits(cwd: &Path, limit: u32) -> Result<Vec<CommitInfo>> {
    let limit = format!("-{}", limit.min(100));
    let log = match git(cwd, &["log", &limit, "--format=%H%x09%an%x09%aI%x09%s"]).await {
        Ok(log) => log,
        Err(error) => {
            if super::checkout::head_is_unborn(cwd).await.unwrap_or(false) {
                // A repository with no commits has no history to show.
                return Ok(Vec::new());
            }
            return Err(error);
        }
    };
    Ok(String::from_utf8_lossy(&log)
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\t');
            Some(CommitInfo {
                sha: fields.next()?.to_owned(),
                author: fields.next()?.to_owned(),
                date: fields.next()?.to_owned(),
                subject: fields.next()?.to_owned(),
            })
        })
        .collect())
}

/// Makes the working files match `target`, leaving HEAD, the index and ignored
/// files alone. `current` is a snapshot of the files as they are now.
pub async fn restore_worktree(cwd: &Path, current: &str, target: &str) -> Result<()> {
    let root = checkout_root(cwd).await?;
    let added = git(
        cwd,
        &[
            "diff",
            "--no-renames",
            "--name-only",
            "-z",
            "--diff-filter=A",
            target,
            current,
            "--",
            ".",
        ],
    )
    .await?;
    for path in added
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
    {
        let path = root.join(String::from_utf8_lossy(path).as_ref());
        std::fs::remove_file(path)?;
    }
    // A selected subtree can be absent from the target tree entirely. Its
    // added files are already removed above; there is no restore path to match.
    if git(
        cwd,
        &["ls-tree", "-r", "--name-only", "-z", target, "--", "."],
    )
    .await?
    .is_empty()
    {
        return Ok(());
    }
    let mut command = command(cwd);
    command
        .args(SAFE_CONFIG)
        .args(BYTE_EXACT)
        .args([
            "restore",
            &format!("--source={target}"),
            "--worktree",
            "--",
            ".",
        ])
        .env("GIT_ATTR_SOURCE", no_attributes(cwd).await?);
    let output = command
        .output()
        .await
        .map_err(|error| CoreError::Git(format!("Could not run git: {error}")))?;
    if !output.status.success() {
        return Err(CoreError::Git(text(&output.stderr)));
    }
    Ok(())
}

/// Changes against `base` (or HEAD), including untracked files.
pub async fn diff(cwd: &Path, base: Option<&str>) -> Result<Vec<FileDiff>> {
    let root = checkout_root(cwd).await?;
    let cwd = root.as_path();
    let base = base.unwrap_or("HEAD");
    let cached_args = [
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--cached",
        base,
    ];
    let base_range = [base];
    let listing_args = ["ls-files", "--others", "--exclude-standard", "-z"];
    let (mut files, cached, listing) = tokio::try_join!(
        tracked_diff(cwd, &base_range),
        git(cwd, &cached_args),
        git(cwd, &listing_args),
    )?;
    super::super::hunk_staging::mark(&mut files, &cached, split_git_patch, patch_chunk_is_for);
    let paths: Vec<_> = listing
        .split(|byte| *byte == 0)
        .filter(|p| !p.is_empty())
        .collect();
    let attributes = untracked_diff_attributes(cwd, &listing, &paths).await?;
    for (path, use_git) in paths.into_iter().zip(attributes) {
        let path = String::from_utf8_lossy(path);
        files.push(if use_git {
            git_untracked_diff(cwd, &path).await?
        } else {
            untracked_diff(cwd, &path).await?
        });
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

/// Staged changes in the index against HEAD (or the empty tree on an unborn branch).
pub async fn staged_diff(cwd: &Path) -> Result<Vec<FileDiff>> {
    let mut files = tracked_diff(cwd, &["--src-prefix=a/", "--dst-prefix=b/", "--cached"]).await?;
    for file in &mut files {
        file.hunk_staging = super::super::hunk_staging::classify(&file.patch, &file.patch);
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_util::testing::{TempDir, run_git};

    #[tokio::test]
    async fn recent_commits_returns_empty_for_unborn_head_and_errors_for_non_repo() {
        let dir = TempDir::new();
        let unborn = dir.path().join("unborn");
        std::fs::create_dir(&unborn).unwrap();
        run_git(&unborn, &["init", "-q"]);
        assert!(recent_commits(&unborn, 10).await.unwrap().is_empty());

        let non_repo = dir.path().join("plain");
        std::fs::create_dir(&non_repo).unwrap();
        assert!(recent_commits(&non_repo, 10).await.is_err());

        let missing = dir.path().join("does-not-exist");
        assert!(recent_commits(&missing, 10).await.is_err());
    }
}
