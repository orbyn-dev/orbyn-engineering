//! Chief checkpoint request/acknowledgement contract for the thread session view.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// The Chief's latest checkpoint request for one worker attempt and whether the worker answered.
pub struct SessionCheckpoint {
    /// `requested` while no worker answer has been observed; `acknowledged` only after a real
    /// worker report or meaningful progress after the request.
    pub state: String,
    /// RFC 3339 time the Chief asked for the checkpoint.
    pub requested_at: String,
    /// The quiet/stall episode at request time: `stuck_quiet` | `possible_stall`.
    pub episode: String,
    /// RFC 3339 worker answer time; absent while the request is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub acknowledged_at: Option<String>,
    /// What confirmed the answer: `report` | `progress`; absent while pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub acknowledged_by: Option<String>,
    /// Bounded, secret-scanned Chief note; absent when none was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub note: Option<String>,
}
}
