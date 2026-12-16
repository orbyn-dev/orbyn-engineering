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

/// Resolves a merge commit whose first parent is A and second parent is B, on the ancestry path
/// from A to the combined commit. This proves the frozen `a_then_b` merge order even when a later
/// resolution commit sits on top of the merge (recorded as the combined commit).
pub(crate) async fn merge_commit_for(
    root: &Path,
    a: &str,
    b: &str,
    combined: &str,
) -> Result<String> {
    let range = format!("{a}..{combined}");
    let listed = git_stdout(root, &["rev-list", "--merges", "--ancestry-path", &range]).await?;
    for merge in listed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let row = git_stdout(root, &["rev-list", "--parents", "-n", "1", merge]).await?;
        let mut parts = row.split_whitespace();
        let _commit = parts.next();
        let first = parts.next();
        let second = parts.next();
        if first == Some(a) && second == Some(b) {
            return Ok(merge.to_owned());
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
