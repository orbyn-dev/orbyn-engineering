//! Code separates index changes from unstaged changes, including on unborn branches.
use std::path::Path;

use orbyn_contracts::FileDiff;
use orbyn_util::error::{CoreError, Result};

use super::diff_parse::{UntrackedDiff, tracked_diff_hardened, untracked_diff_hardened};
use super::exec::{checkout_root_hardened, git_hardened, git_hardened_raw, text};

async fn exact_root(root: &Path) -> Result<()> {
    if checkout_root_hardened(root).await? != root {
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
    let mut files = tracked_diff_hardened(root, &args).await?;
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
                match untracked_diff_hardened(root, path).await? {
                    UntrackedDiff::Diff(diff) => files.push(diff),
                    UntrackedDiff::Skipped(reason) => {
                        tracing::warn!(path, reason, "skipping untracked file whose diff failed");
                    }
                }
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
        if head_is_unborn(root).await? {
            // On an unborn HEAD `git reset` fails because HEAD cannot be resolved.
            // `--cached -f` removes only the index entry (even if the working copy diverged)
            // and never touches the working tree file.
            git_hardened(
                root,
                &[
                    "--literal-pathspecs",
                    "rm",
                    "--cached",
                    "-f",
                    "-q",
                    "--",
                    path,
                ],
            )
            .await?;
        } else {
            git_hardened(root, &["--literal-pathspecs", "reset", "-q", "--", path]).await?;
        }
    }
    Ok(())
}

fn strip_line_end(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let stripped = text
        .strip_suffix('\n')
        .map(|trimmed| trimmed.strip_suffix('\r').unwrap_or(trimmed))
        .unwrap_or(&text);
    stripped.to_owned()
}

fn git_err(stderr: &[u8], fallback: &str) -> CoreError {
    let detail = text(stderr);
    CoreError::Git(if detail.is_empty() {
        fallback.into()
    } else {
        detail
    })
}

/// Confirms whether `HEAD` is genuinely an unborn symbolic branch ref rather than a born commit
/// or a corrupt/unreadable repository state. Real Git and spawn failures propagate as `Err`.
pub(super) async fn head_is_unborn(root: &Path) -> Result<bool> {
    let verify = git_hardened_raw(root, &["rev-parse", "--verify", "-q", "HEAD"]).await?;
    if verify.status.success() {
        return Ok(false);
    }
    if verify.status.code() != Some(1) || !verify.stdout.is_empty() || !verify.stderr.is_empty() {
        return Err(git_err(&verify.stderr, "HEAD could not be resolved."));
    }
    let sym = git_hardened_raw(root, &["symbolic-ref", "-q", "HEAD"]).await?;
    if !sym.status.success() || !sym.stderr.is_empty() {
        return Err(git_err(&sym.stderr, "HEAD could not be resolved."));
    }
    let target_ref = strip_line_end(&sym.stdout);
    if target_ref.is_empty() {
        return Err(CoreError::Git("HEAD could not be resolved.".into()));
    }
    let listed = git_hardened_raw(
        root,
        &["for-each-ref", "--format=%(refname)", "--", &target_ref],
    )
    .await?;
    if !listed.status.success() || !listed.stdout.is_empty() || !listed.stderr.is_empty() {
        return Err(git_err(&listed.stderr, "HEAD target ref is invalid."));
    }
    let git_path = git_hardened_raw(root, &["rev-parse", "--git-path", &target_ref]).await?;
    if !git_path.status.success() || !git_path.stderr.is_empty() {
        return Err(git_err(
            &git_path.stderr,
            "HEAD target ref path could not be resolved.",
        ));
    }
    let raw_ref_path = strip_line_end(&git_path.stdout);
    if raw_ref_path.is_empty() {
        return Err(CoreError::Git(
            "HEAD target ref path could not be resolved.".into(),
        ));
    }
    let ref_path = root.join(raw_ref_path);
    match std::fs::symlink_metadata(&ref_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Ok(_) => Err(CoreError::Git(format!(
            "HEAD target ref '{target_ref}' exists on disk but could not be resolved."
        ))),
        Err(error) => Err(CoreError::Git(format!(
            "Could not inspect HEAD target ref '{target_ref}': {error}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_util::testing::{TempDir, run_git};

    #[tokio::test]
    async fn unborn_head_stage_and_unstage_preserve_working_tree() {
        let dir = TempDir::new();
        let root = dir.path().join("unborn");
        std::fs::create_dir_all(&root).unwrap();
        run_git(&root, &["init", "-q", "-b", "main"]);
        let root = orbyn_util::util::canonicalize(&root).unwrap();

        std::fs::write(root.join("first.txt"), "v1\n").unwrap();
        let unstaged = checkout_changes(&root, false, |_| true).await.unwrap();
        assert_eq!(unstaged.len(), 1);
        assert_eq!(unstaged[0].path, "first.txt");

        set_checkout_stage(&root, "first.txt", true).await.unwrap();
        let staged = checkout_changes(&root, true, |_| true).await.unwrap();
        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].path, "first.txt");

        // Unstaging a clean staged file on unborn HEAD removes it from the index only.
        set_checkout_stage(&root, "first.txt", false).await.unwrap();
        assert!(
            checkout_changes(&root, true, |_| true)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            std::fs::read_to_string(root.join("first.txt")).unwrap(),
            "v1\n"
        );

        // Unstaging when working tree content diverged after staging also succeeds on unborn HEAD.
        set_checkout_stage(&root, "first.txt", true).await.unwrap();
        std::fs::write(root.join("first.txt"), "v2\n").unwrap();
        set_checkout_stage(&root, "first.txt", false).await.unwrap();
        assert!(
            checkout_changes(&root, true, |_| true)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            std::fs::read_to_string(root.join("first.txt")).unwrap(),
            "v2\n"
        );
    }

    #[tokio::test]
    async fn born_head_unstage_resets_index_without_staging_deletion_and_corrupt_head_errors() {
        let dir = TempDir::new();
        let root = dir.path().join("born");
        std::fs::create_dir_all(&root).unwrap();
        run_git(&root, &["init", "-q", "-b", "main"]);
        let root = orbyn_util::util::canonicalize(&root).unwrap();
        std::fs::write(root.join("tracked.txt"), "base\n").unwrap();
        run_git(&root, &["add", "."]);
        run_git(
            &root,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.test",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        );

        assert!(!head_is_unborn(&root).await.unwrap());
        std::fs::write(root.join("tracked.txt"), "edited\n").unwrap();
        set_checkout_stage(&root, "tracked.txt", true)
            .await
            .unwrap();
        assert_eq!(
            checkout_changes(&root, true, |_| true).await.unwrap().len(),
            1
        );

        // Unstaging on a born repo uses `git reset` (restoring index to HEAD), not `git rm --cached`.
        set_checkout_stage(&root, "tracked.txt", false)
            .await
            .unwrap();
        assert!(
            checkout_changes(&root, true, |_| true)
                .await
                .unwrap()
                .is_empty()
        );
        let unstaged = checkout_changes(&root, false, |_| true).await.unwrap();
        assert_eq!(unstaged.len(), 1);
        assert_eq!(unstaged[0].status, "modified");
        assert_eq!(
            std::fs::read_to_string(root.join("tracked.txt")).unwrap(),
            "edited\n"
        );

        // A corrupt target ref must error instead of being misclassified as an unborn HEAD.
        std::fs::write(root.join(".git/refs/heads/main"), "not-a-valid-sha\n").unwrap();
        assert!(head_is_unborn(&root).await.is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn checkout_changes_uses_hardened_git_and_ignores_repo_filters() {
        let dir = TempDir::new();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        run_git(&root, &["init", "-q", "-b", "main"]);
        let root = orbyn_util::util::canonicalize(&root).unwrap();
        std::fs::write(root.join(".gitattributes"), "*.txt filter=spy\n").unwrap();
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        run_git(&root, &["add", "."]);
        run_git(
            &root,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.test",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        );
        let marker = dir.path().join("filter-ran");
        let script = dir.path().join("spy.sh");
        std::fs::write(&script, "#!/bin/sh\ntouch \"$1\"\ncat\n").unwrap();
        run_git(
            &root,
            &[
                "config",
                "filter.spy.clean",
                &format!("sh {} {}", script.display(), marker.display()),
            ],
        );
        std::fs::write(root.join("a.txt"), "two\n").unwrap();
        let changes = checkout_changes(&root, false, |_| true).await.unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, "a.txt");
        assert!(
            !marker.exists(),
            "checkout_changes must not execute repository filters"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn checkout_changes_skips_unreadable_untracked_file_without_aborting_diff() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        run_git(&root, &["init", "-q", "-b", "main"]);
        let root = orbyn_util::util::canonicalize(&root).unwrap();
        std::fs::write(root.join("good.txt"), "hello\n").unwrap();
        let blocked = root.join("blocked.txt");
        std::fs::write(&blocked, "secret\n").unwrap();
        std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).unwrap();

        struct Restore(std::path::PathBuf);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o644));
            }
        }
        let _restore = Restore(blocked);

        let changes = checkout_changes(&root, false, |_| true).await.unwrap();
        assert!(
            changes.iter().any(|file| file.path == "good.txt"),
            "valid untracked files stay present when another untracked file cannot be read"
        );
        assert!(matches!(
            untracked_diff_hardened(&root, "missing-untracked.txt")
                .await
                .unwrap(),
            UntrackedDiff::Skipped(_)
        ));
        assert!(
            untracked_diff_hardened(&dir.path().join("no-such-repo"), "x.txt")
                .await
                .is_err()
        );
    }
}
