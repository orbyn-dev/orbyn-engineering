//! Code separates index changes from unstaged changes, including on unborn branches.
use std::path::Path;

use orbyn_contracts::FileDiff;
use orbyn_util::error::{CoreError, Result};

use super::diff_parse::{tracked_diff, untracked_diff};
use super::exec::{checkout_root, git_hardened};

async fn exact_root(root: &Path) -> Result<()> {
    if checkout_root(root).await? != root {
        return Err(CoreError::NotFound("checkout".into()));
    }
    Ok(())
}

pub async fn checkout_changes(
    root: &Path,
    staged: bool,
    allowed: impl Fn(&str) -> bool,
) -> Result<Vec<FileDiff>> {
    exact_root(root).await?;
    // Show renames as delete + add so a path action always affects just its row.
    let mut args = vec!["--src-prefix=a/", "--dst-prefix=b/", "--no-renames"];
    if staged {
        args.push("--cached");
    }
    let mut files = tracked_diff(root, &args).await?;
    files.retain(|file| allowed(&file.path));
    if !staged {
        let paths =
            git_hardened(root, &["ls-files", "--others", "--exclude-standard", "-z"]).await?;
        for raw in paths
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
        {
            if let Ok(path) = std::str::from_utf8(raw)
                && allowed(path)
            {
                files.push(untracked_diff(root, path).await?);
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

pub async fn set_checkout_stage(root: &Path, path: &str, stage: bool) -> Result<()> {
    exact_root(root).await?;
    // A missing path may have been a directory before deletion. Even a literal Git
    // pathspec would otherwise stage every file underneath it.
    let tracked = git_hardened(
        root,
        &[
            "--literal-pathspecs",
            "ls-files",
            "--cached",
            "-z",
            "--",
            path,
        ],
    )
    .await?;
    if tracked
        .split(|byte| *byte == 0)
        .any(|entry| !entry.is_empty() && entry != path.as_bytes())
    {
        return Err(CoreError::Invalid("Choose one changed file.".into()));
    }
    if stage {
        git_hardened(root, &["--literal-pathspecs", "add", "-A", "--", path]).await?;
    } else {
        // An exact index entry or a staged deletion must exist, even for a missing file.
        let names = git_hardened(
            root,
            &[
                "--literal-pathspecs",
                "diff",
                "--cached",
                "--no-renames",
                "--name-only",
                "-z",
                "--",
                path,
            ],
        )
        .await?;
        if names.strip_suffix(&[0]) != Some(path.as_bytes()) {
            return Err(CoreError::Invalid("Choose one staged file.".into()));
        }
        git_hardened(root, &["--literal-pathspecs", "reset", "-q", "--", path]).await?;
    }
    Ok(())
}
