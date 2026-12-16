//! Git and workspace verification helpers for the trusted Reality evidence producer.
use std::path::Path;

use orbyn_contracts::{
    ComparisonClassification, ComparisonState, ComparisonVariant, ComparisonVersionStatus,
    CounterexampleComparison,
};

use crate::error::{CoreError, Result};
use crate::source_control::git::git_hardened_output_capped;

const MAX_GIT_OUTPUT: usize = 64 * 1024;

pub(crate) fn stale(reason: impl Into<String>) -> CoreError {
    CoreError::Stale(reason.into())
}

pub(crate) fn object_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn digest64(value: &str) -> bool {
    let value = value.strip_prefix("sha256:").unwrap_or(value);
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) async fn git_stdout(root: &Path, args: &[&str]) -> Result<String> {
    let (status, bytes) = git_hardened_output_capped(root, args, MAX_GIT_OUTPUT).await?;
    if !status.success() {
        return Err(stale("A required git reference could not be resolved."));
    }
    Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
}

pub(crate) async fn resolve_commit(root: &Path, reference: &str) -> Result<String> {
    let commit = git_stdout(
        root,
        &["rev-parse", "--verify", &format!("{reference}^{{commit}}")],
    )
    .await?;
    if !object_id(&commit) {
        return Err(stale("A required commit is not a full object id."));
    }
    Ok(commit)
}

pub(crate) async fn resolve_tree(root: &Path, commit: &str) -> Result<String> {
    let tree = git_stdout(
        root,
        &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
    )
    .await?;
    if !object_id(&tree) {
        return Err(stale("A required tree is not a full object id."));
    }
    Ok(tree)
}

pub(crate) async fn is_ancestor(root: &Path, ancestor: &str, descendant: &str) -> Result<bool> {
    let (status, _) = git_hardened_output_capped(
        root,
        &["merge-base", "--is-ancestor", ancestor, descendant],
        256,
    )
    .await?;
    Ok(status.success())
}

/// Verifies the physical workspace is a clean checkout at exactly `commit`/`tree`.
pub(crate) async fn workspace_state(root: &Path) -> Result<(String, String, bool)> {
    let canonical = crate::util::canonicalize(root)
        .map_err(|_| stale("A bound candidate workspace no longer exists."))?;
    if !canonical.is_dir() {
        return Err(stale("A bound candidate workspace is not a directory."));
    }
    let top = git_stdout(&canonical, &["rev-parse", "--show-toplevel"]).await?;
    let top = crate::util::canonicalize(Path::new(&top))
        .map_err(|_| stale("The candidate checkout root could not be resolved."))?;
    if top != canonical || canonical != root {
        return Err(stale("A workspace must be the canonical checkout root."));
    }
    let commit = resolve_commit(&canonical, "HEAD").await?;
    let tree = resolve_tree(&canonical, &commit).await?;
    let (status, bytes) =
        git_hardened_output_capped(&canonical, &["status", "--porcelain"], MAX_GIT_OUTPUT).await?;
    if !status.success() {
        return Err(stale("A bound candidate workspace could not be inspected."));
    }
    Ok((commit, tree, bytes.is_empty()))
}

/// Canonical physical workspace path: the runner reports real paths; a symlink or display path
/// that does not resolve to the real directory is refused as an isolation receipt.
pub(crate) fn canonical_workspace(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 512 || trimmed.chars().any(char::is_control)
    {
        return Err(stale("A candidate workspace identity is malformed."));
    }
    let canonical = crate::util::canonicalize(Path::new(trimmed))
        .map_err(|_| stale("A candidate workspace does not resolve to a physical directory."))?;
    if !canonical.is_dir() {
        return Err(stale("A candidate workspace is not a directory."));
    }
    let canonical = canonical.to_string_lossy().into_owned();
    if canonical != trimmed {
        return Err(stale(
            "A candidate workspace is not a canonical physical path.",
        ));
    }
    Ok(canonical)
}

/// Only single-parent resolution commits may follow the exact two-parent A/B merge.
/// Inspect the full parent list separately so first-parent traversal cannot hide extra parents.
pub(crate) async fn merge_commit_for(
    root: &Path,
    a: &str,
    b: &str,
    combined: &str,
) -> Result<String> {
    let merge = git_stdout(
        root,
        &[
            "rev-list",
            "--first-parent",
            "--merges",
            "-n",
            "1",
            combined,
        ],
    )
    .await?;
    if object_id(&merge) {
        let row = git_stdout(root, &["rev-list", "--parents", "-n", "1", &merge]).await?;
        if row.split_whitespace().eq([merge.as_str(), a, b]) {
            return Ok(merge);
        }
    }
    Err(stale(
        "The combined commit is not a merge of A then B in the frozen order.",
    ))
}

pub(crate) fn allowed_classification(classification: Option<ComparisonClassification>) -> bool {
    matches!(
        classification,
        Some(
            ComparisonClassification::Clean
                | ComparisonClassification::InvestigateA
                | ComparisonClassification::InvestigateB
                | ComparisonClassification::InvestigateBoth
        )
    )
}

pub(crate) fn allowed_state(state: ComparisonState) -> bool {
    !matches!(
        state,
        ComparisonState::Running | ComparisonState::Inconclusive
    )
}

/// Returns the repeat-consistent attempt counts for a version: (attempts, repeats, failures).
pub(crate) fn version_attempts(
    status: ComparisonVersionStatus,
    repeats: u32,
    failures: u32,
) -> Result<(u32, u32, u32)> {
    // A comparison version performs one initial observation plus fresh repeats. `repeats` is the
    // total observation count; Reality's contract calls the fresh repeats `repeats` and the
    // total `attempts`, requiring at least three fresh repeats and attempts = repeats + 1.
    if repeats < 4 {
        return Err(stale(
            "A comparison version needs one initial observation and at least three fresh repeats.",
        ));
    }
    let attempts = repeats;
    let fresh = repeats - 1;
    match status {
        ComparisonVersionStatus::Pass if failures == 0 => Ok((attempts, fresh, 0)),
        ComparisonVersionStatus::ConfirmedFailure if failures == repeats => {
            Ok((attempts, fresh, attempts))
        }
        _ => Err(stale(
            "A comparison version is unconfirmed, unstable or incomplete and cannot be imported.",
        )),
    }
}

pub(crate) fn observed_tree(
    comparison: &CounterexampleComparison,
    variant: ComparisonVariant,
) -> Result<&orbyn_contracts::RunnerTree> {
    comparison
        .versions
        .iter()
        .find(|version| version.variant == variant)
        .and_then(|version| version.observed_tree.as_ref())
        .ok_or_else(|| stale("A comparison version has no observed tree."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{TempDir, git, run_git};

    fn checkout() -> TempDir {
        let dir = TempDir::new();
        let root = dir.path();
        run_git(root, &["init", "-b", "main"]);
        run_git(root, &["config", "user.name", "Reality fixture"]);
        run_git(root, &["config", "user.email", "test@example.invalid"]);
        run_git(root, &["commit", "--allow-empty", "-m", "base"]);
        dir
    }

    #[tokio::test]
    async fn a_clean_subdirectory_is_not_a_workspace() {
        let dir = checkout();
        let root = crate::util::canonicalize(dir.path()).unwrap();
        let nested = root.join("nested");
        std::fs::create_dir(&nested).unwrap();
        assert!(workspace_state(&root).await.unwrap().2);
        assert!(workspace_state(&nested).await.is_err());
    }

    #[tokio::test]
    async fn only_linear_resolutions_may_follow_the_exact_pair() {
        let dir = checkout();
        let root = dir.path();
        let commit = |message: &str, parents: &[&str]| {
            let mut args = vec!["commit-tree", "HEAD^{tree}", "-m", message];
            for parent in parents {
                args.extend(["-p", *parent]);
            }
            let output = git(root, &args);
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        let a = commit("A", &["HEAD"]);
        let b = commit("B", &["HEAD"]);
        let c = commit("C", &["HEAD"]);
        let pair = commit("pair", &[&a, &b]);
        let first = commit("first resolution", &[&pair]);
        let last = commit("second resolution", &[&first]);
        for valid in [&pair, &last] {
            assert_eq!(merge_commit_for(root, &a, &b, valid).await.unwrap(), pair);
        }
        for invalid in [
            commit("reverse", &[&b, &a]),
            commit("octopus", &[&a, &b, &c]),
            commit("extra merge", &[&pair, &c]),
            commit("side merge", &[&c, &pair]),
        ] {
            assert!(merge_commit_for(root, &a, &b, &invalid).await.is_err());
        }
    }
}
