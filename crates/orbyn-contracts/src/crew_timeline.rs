//! One Crew task's ledger lines over HTTP (Crew Preview, KC8; docs/crew.md): what happened to the task around a
//! restart, in the order it happened, for the Report page's ledger. A line is a kind, a time and at most one number or
//! one fixed word. Nothing here carries the audit row's actor, target, thread, run, worker name or free text.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// What a ledger line says about the task.
pub enum CrewTaskLedgerKind {
    /// The worker died with the app and the task resumed once (`round` says from which verified round).
    Resumed,
    /// A restart stopped the task (`why` says why: `already_resumed` is the second death).
    RestartStopped,
    /// The app's off time was not charged to the task's budget (`secs`).
    DowntimeExcused,
    /// The person or the service cancelled the task.
    Cancelled,
    /// The task's own checks were run again.
    RerunChecksDone,
    /// A stopped task was started again.
    StopRetried,
}
}

wire! {
/// One line of a task's ledger.
pub struct CrewTaskLedgerLine {
    #[ts(type = "number")]
    pub id: i64,
    /// When the line was written, RFC 3339.
    pub at: String,
    pub kind: CrewTaskLedgerKind,
    /// `Resumed`: the verified round the worker restarts from.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub round: Option<u32>,
    /// `DowntimeExcused`: the whole seconds the app was off.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub secs: Option<u32>,
    /// `RestartStopped`: a fixed word such as `already_resumed`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub why: Option<String>,
}
}

wire! {
/// One page of a task's ledger lines, oldest first.
pub struct CrewTaskLedger {
    pub task_id: String,
    pub lines: Vec<CrewTaskLedgerLine>,
    pub total: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub next_offset: Option<u32>,
}
}
