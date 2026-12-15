//! Git index flags that hide an edit. After `git update-index --assume-unchanged f` or `--skip-worktree f`, a change to `f`
//! does not show in `git diff`, so every git-based check (`file_scope`, `diff_size`) is blind to it. The core records the
//! flagged entries (`git ls-files -v`: a lowercase tag, or `S`) before admission and every verification. Any flag refuses
//! admission or fails verification, including flags from a sparse checkout. Cost is proportional to the tracked files,
//! with no file reads. A write outside the checkout remains outside these checks.

use std::path::Path;

use crate::error::Result;

/// The entries the index flags as hiding changes. A Git that cannot list the index is an error and never an empty
/// list: a caller has to tell "this checkout has no flags" from "Git did not answer", or a transient failure reads as a
/// clean index and a refusal blames flags the checkout does not have.
pub async fn flagged(root: &Path) -> Result<Vec<String>> {
    let out = crate::source_control::git::git_hardened(root, &["ls-files", "-v", "-z"]).await?;
    let mut paths: Vec<String> = out
        .split(|b| *b == 0)
        .filter_map(|entry| {
            let text = String::from_utf8_lossy(entry);
            let (tag, path) = text.split_once(' ')?;
            let tag = tag.chars().next()?;
            (tag.is_lowercase() || tag == 'S').then(|| path.to_owned())
        })
        .collect();
    paths.sort();
    paths.dedup();
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{TempDir, run_git};

    /// A Git that cannot list the index is an error, not a clean index: a caller that reads `None`
    /// as "no flags" would refuse the start with flags nobody set, or admit a checkout it could not
    /// check, depending on which way it read the answer.
    #[tokio::test]
    async fn a_git_that_cannot_list_the_index_is_an_error_and_not_an_empty_list() {
        let dir = TempDir::new();
        let error = flagged(dir.path())
            .await
            .expect_err("a folder outside Git has no index to list");
        assert!(
            error.public_message().contains("not a git repository"),
            "the error carries Git's own refusal: {error}"
        );
    }

    #[tokio::test]
    async fn a_clean_index_lists_nothing_and_a_hidden_edit_is_named() {
        let dir = TempDir::new();
        let root = dir.path();
        run_git(root, &["init", "-q", "-b", "main"]);
        run_git(root, &["config", "user.email", "t@example.test"]);
        run_git(root, &["config", "user.name", "T"]);
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        run_git(root, &["add", "a.txt"]);
        assert_eq!(flagged(root).await.unwrap(), Vec::<String>::new());
        run_git(root, &["update-index", "--assume-unchanged", "a.txt"]);
        assert_eq!(flagged(root).await.unwrap(), vec!["a.txt".to_owned()]);
    }
}
