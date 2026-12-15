//! The merge queue, the after-merge Review queue and the watch on main (slice 4f, part 2). See the [README](../README.md).
//! Forge merges use durable intent and commit-bound receipts. Local integration is a separate compatibility path.

mod api;
mod correction;
mod forge;
mod gitops;
mod queue;
mod review_post;
mod safety;
mod tool;
mod watch;

#[allow(unused_imports)]
pub(in crate::crew::autopilot::merge) use forge::{resolve as forge_resolve, watch as forge_watch};
#[allow(unused_imports)]
pub(in crate::crew::autopilot::merge) use review_post::{
    comment, digest, digest_claim, evidence, review_queue,
};
#[allow(unused_imports)]
pub(in crate::crew::autopilot::merge) use safety::{
    guard, holds, recover, revert_scope, risk, solo,
};

pub use api::{
    Answering, COMMENT_MAX, DIGEST_HOURS_MAX, OFFSET_MAX, PAGE_DEFAULT, PAGE_MAX, Page, valid_id,
};
pub(crate) use gitops::{Scratch, clear_scratch, repo_checks};
pub use guard::{check_words, owed_lanes, sensitive};
pub use holds::lane_ran;
pub use queue::{MergeOutcome, MergeTarget};
pub use review_queue::{ReviewAnswer, ReviewItem, ReviewQueue};
pub use risk::{DiffFacts, Rate, RecentTotals, Risk, Scored, area_of, areas_of, score};
pub use tool::MERGE_TOOLS;
pub(crate) use tool::specs as merge_tool_specs;
pub use tool::{MergeOperation, MergeRequest};
pub use watch::WatchOutcome;

/// The review window of a merge, in seconds: high 4 hours, medium 24 hours, low batched with no deadline
/// (docs/crew.md, "Autopilot decisions").
pub fn review_window(risk: Risk) -> Option<i64> {
    match risk {
        Risk::High => Some(4 * 3600),
        Risk::Medium => Some(24 * 3600),
        Risk::Low => None,
    }
}
