//! F5 restore-once state for one worker's latest compaction episode (session read model).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// The worker's restore-once state for its latest compaction episode, when it asked to restore its
/// own last recorded pre-compaction plan. `awaiting` applies once at the next run; `restored` has
/// the application time; `unavailable` means no pre-compaction plan snapshot was recorded.
pub struct SessionPlanRecovery {
    /// `awaiting` | `restored` | `unavailable`.
    pub state: String,
    /// Opaque compaction episode, `compaction:<event seq>`.
    pub episode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub requested_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub restored_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub item_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub unfinished: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub plan_digest: Option<String>,
    /// Honest note: recorded data only, never an invented plan or the Chief's checklist.
    pub note: String,
}
}
