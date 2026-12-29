//! Autopilot (slice 4f), backend only: the lead approves what an agent asks for, code limits what
//! the lead may approve, and the person reviews what reached main. See the [README](README.md).

mod areas;
pub(in crate::crew::autopilot) use orbyn_crew::autopilot::blast;
mod engine;
mod hard;
mod held;
pub(in crate::crew) use held::HeldWaiting;
pub(in crate::crew::autopilot) use orbyn_crew::autopilot::hosts;
pub(super) mod ledger;
pub(super) mod merge;
mod review;
mod runtime;
pub(in crate::crew::autopilot) use orbyn_crew::autopilot::shell;
mod targets;
pub(in crate::crew::autopilot) use orbyn_crew::autopilot::tier;
pub(in crate::crew::autopilot) use orbyn_crew::autopilot::tripwire;

#[allow(unused_imports)]
pub(in crate::crew::autopilot) use hard::tools as hard_tools;
#[allow(unused_imports)]
pub(in crate::crew::autopilot) use runtime::{chain, comment, exit, notices, presence, screen};

pub(in crate::crew) use areas::valid_area;
pub(crate) use areas::{AreaCache, PROMOTE_WINDOW_DAYS, event_record};
pub use chain::{Answer, Approver, Approvers, Outcome, Summary};
pub use hard::{RULES, Refusal, Scene, refuse};
pub use held::{APPROVAL_LIFETIME_SECS, HELD_LIFETIME_SECS, HeldBook, SHOWN_MAX};
pub(in crate::crew) use hosts::allowed_host_notes;
pub use hosts::read_allowed_hosts;
pub(crate) use merge::merge_tool_specs;
pub use merge::{
    Answering, COMMENT_MAX, DIGEST_HOURS_MAX, DiffFacts, MERGE_TOOLS, MergeOperation, MergeOutcome,
    MergeRequest, MergeTarget, OFFSET_MAX, PAGE_DEFAULT, PAGE_MAX, Page, Rate, RecentTotals,
    ReviewAnswer, ReviewItem, ReviewQueue, Risk, Scored, WatchOutcome, area_of, areas_of,
    check_words, lane_ran, owed_lanes, review_window, score, sensitive, valid_id,
};
pub use orbyn_crew::autopilot::Mode;
pub use review::{Autopilot, ModeScope};
pub(crate) use review::{GateReview, validate_channel_owned_path};
pub(crate) use screen::Screened;
pub use tier::{Grants, Need, tier_of};
#[allow(unused_imports)]
pub(crate) use tripwire::hidden;
pub use tripwire::{IN_A_ROW, IN_A_RUN, injection_in};
