//! Observed-tree validation for variant-aware runners: the runner must identify the clean tree
//! it executed and prove it is the frozen base or candidate revision. A missing, dirty, malformed
//! or mismatched tree is inconclusive, never a pass.

use orbyn_contracts::{ComparisonVariant, RunnerTree, RunnerVariant};

use super::super::RunnerFailure;
use super::support;

pub(super) fn object_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A variant-aware runner must identify the clean tree it executed and prove it is the frozen
/// base or candidate revision. A missing, dirty or mismatched tree is inconclusive, never a pass.
pub(super) fn validate_observed_tree(
    variant: &RunnerVariant,
    observed: Option<&RunnerTree>,
) -> std::result::Result<RunnerTree, RunnerFailure> {
    let Some(tree) = observed else {
        return Err(RunnerFailure {
            reason: "The runner did not identify the candidate tree it observed.".into(),
            timed_out: false,
        });
    };
    if !tree.clean {
        return Err(RunnerFailure {
            reason: "The runner observed a dirty candidate tree.".into(),
            timed_out: false,
        });
    }
    if tree.commit.trim().is_empty()
        || tree.tree.trim().is_empty()
        || tree.tree_digest.trim().is_empty()
        || tree.workspace.trim().is_empty()
        || tree.binary_digest.trim().is_empty()
        || tree.ui_digest.trim().is_empty()
    {
        return Err(RunnerFailure {
            reason: "The runner returned an incomplete candidate tree identity.".into(),
            timed_out: false,
        });
    }
    if !object_id(&tree.commit) || !object_id(&tree.tree) {
        return Err(RunnerFailure {
            reason: "The runner returned a malformed candidate commit or tree object id.".into(),
            timed_out: false,
        });
    }
    if tree.workspace.chars().count() > 512 || tree.workspace.chars().any(char::is_control) {
        return Err(RunnerFailure {
            reason: "The runner returned a malformed candidate workspace identity.".into(),
            timed_out: false,
        });
    }
    let Some(stamp) = tree.build_stamp.as_ref() else {
        return Err(RunnerFailure {
            reason: "The runner did not retain the candidate build stamp.".into(),
            timed_out: false,
        });
    };
    if stamp.builder.trim().is_empty()
        || stamp.builder.chars().count() > 200
        || stamp.builder.chars().any(char::is_control)
    {
        return Err(RunnerFailure {
            reason: "The runner returned a malformed variant builder.".into(),
            timed_out: false,
        });
    }
    if stamp.tree_digest != tree.tree_digest
        || stamp.tree.trim().is_empty()
        || stamp.tree != tree.tree
        || stamp.commit.trim().is_empty()
        || stamp.commit != tree.commit
    {
        return Err(RunnerFailure {
            reason: "The candidate build stamp does not match the observed tree.".into(),
            timed_out: false,
        });
    }
    // Only the base slot is expected to match the frozen base revision: A, B and combined are
    // their own candidate trees and match their candidate revision (A/B) or are recorded as
    // observed (combined, an A+B merge with no single frozen candidate revision).
    if variant.slot == ComparisonVariant::Base
        && !support::revision_matches(&tree.commit, &variant.base_revision)
    {
        return Err(RunnerFailure {
            reason: "The observed base tree does not match the frozen base revision.".into(),
            timed_out: false,
        });
    }
    let candidate_revision = match variant.slot {
        ComparisonVariant::A => variant.a.revision.as_deref(),
        ComparisonVariant::B => variant.b.revision.as_deref(),
        ComparisonVariant::Base | ComparisonVariant::Combined => None,
    };
    if let Some(expected) = candidate_revision
        && !support::revision_matches(&tree.commit, expected)
    {
        return Err(RunnerFailure {
            reason: "The observed candidate tree does not match the frozen candidate revision."
                .into(),
            timed_out: false,
        });
    }
    Ok(tree.clone())
}
