//! A person's proof of a Crew task's checks on its pull request's current head (Crew Preview). Local only; an agent cannot
//! send it. The answer is counts and outcomes: it never holds a check's command, its output or what it proves, because that is
//! the answer key (SPEC.md H1). The checks and their text reach the Run page through the run read (`FlowRunProof`), once the
//! task is final.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CrewRerunGate;

wire! {
/// The answer to a proof on the pull request's head. No command, output, excerpt or claim of any check is in it, and no
/// Evidence id. The proof itself is stored keyed to `head`; the task's own Evidence, Gate and state are unchanged.
pub struct CrewHeadProofDone {
    /// The task's id.
    pub task: String,
    /// The forge's pull request number.
    pub pull: u32,
    /// The pull request's head the checks ran on, in full. The proof covers this commit and no other.
    pub head: String,
    /// How many checks the key has.
    pub total: u32,
    /// How many ran.
    pub ran: u32,
    /// How many of those passed.
    pub passed: u32,
    /// How many the command guard refused. They were not run, and a refused check keeps the verdict from passing.
    pub refused: u32,
    /// How many are of a kind this version does not run.
    pub skipped: u32,
    /// What the verifier decided on this head. `none` when it decided nothing; nothing is stored then.
    pub gate: CrewRerunGate,
    /// The ids of the checks the guard refused, never their commands or the rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub refused_checks: Option<Vec<String>>,
}
}
