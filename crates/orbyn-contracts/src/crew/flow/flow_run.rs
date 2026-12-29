//! Crew Run page (Preview): what the Run view and the Run tab read about one work task (`docs/crew-run-page.md`). The page
//! is generated on the person's device from the run's own records: the prompt, the checks of the latest verification
//! round, what was not verified and the pull request the task made. The route is Local, so a check's command and what it
//! proves are withheld until the task is final (`passed`, `stopped` or `cancelled`); a finished task never names a key of
//! another task of its crew that is still running. The answer key's id, its expectations and an output excerpt are never
//! in it.
//!
//! The forge's own pull request URL and the pull request's current head are not stored for a Crew pull request, so they are
//! not in this read: the publish would have to record the link, which is the remaining work on `docs/crew-run-page.md`.
//! Times are RFC 3339 and a length is counted in characters.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::crew::CheckKind;

wire! {
/// The person's brief as the Run page quotes it: redacted, cut at the page's length, and flagged when a value was hidden.
pub struct FlowRunPrompt {
    pub text: String,
    /// A secret, a key or one of the person's own patterns was hidden in `text`.
    pub hidden: bool,
    /// The brief was longer than one page shows.
    pub truncated: bool,
}
}

wire! {
/// One check the verifier ran for the run: the command as written, how it ended, how long it took, the commit it ran on
/// and what it proves. `label` and `proves` are empty until the task is final; a repro or a finding's comparison is never
/// a check here. No output excerpt and no answer key.
pub struct FlowRunCheck {
    pub label: String,
    /// `pass`, `fail`, `error` or `skipped`.
    pub outcome: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub exit_code: Option<u32>,
    #[ts(type = "number")]
    pub duration_ms: u64,
    pub proves: String,
    /// The commit the check ran on.
    pub commit: String,
    /// `preview`, `accessibility_audit`, `performance_budget`, `visual_compare` or `screenshot_only` for a page check,
    /// read from the row's own label once the task is final; absent for every other kind and until then.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub kind: Option<String>,
    /// A skipped page check's recorded limit: the sentence that says what it needed, as written when it was skipped.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub limit: Option<String>,
    /// What the page check observed, as it was stored (already capped and scrubbed). Absent for every other check, for a row
    /// stored before this existed, and until the task is final.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub page: Option<crate::crew::PageDetail>,
}
}

wire! {
/// The Crew task whose run published one pull request, as the pull request page's Run tab reads it. Only the task's own
/// forge intent says so: another repository's number, a branch name or a title never links a pull request to a task.
pub struct FlowRunLink {
    /// The Crew task whose Flow read the Run tab shows.
    pub task: String,
}
}

wire! {
/// The checks a person ran on the pull request's head, stored keyed to that head (`POST /api/crew/tasks/{id}/prove-head`). The
/// page compares `head` with the pull request's current head, which this read does not know: equal and `passed` clears the
/// stale banner. `checks` follows the same text rule as the run's own: the command and what it proves are empty until the task
/// is final.
pub struct FlowRunProof {
    /// The pull request's head the checks ran on, in full.
    pub head: String,
    /// `passed` or `failed`: the verifier's verdict on that head.
    pub outcome: String,
    /// When the proof was stored, RFC 3339.
    pub at: String,
    pub checks: Vec<FlowRunCheck>,
}
}

wire! {
/// The pull request one task made, from its forge intent and its result: the number the forge gave it and what the run
/// published. A task Orbyn opened no pull request for has none.
pub struct FlowRunPull {
    /// The forge's pull request number.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub number: Option<u32>,
    /// The branch the run published, or the forge intent's source when the run named none.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub branch: Option<String>,
    /// The commit the run published.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub commit: Option<String>,
    /// The forge's own address for the pull request, as the publish recorded it. Absent for a pull request recorded
    /// before the address was kept, or one found on the forge's list after an interrupted publish.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub url: Option<String>,
    /// The head commit the run published to the forge, in full: the commit the proof covers. The pull request's current
    /// head is not here (the read starts no process); the page compares it with the pull request page's own read.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub head: Option<String>,
    /// The newest proof a person stored for this pull request's head, when there is one. Absent until a proof ran, and for a
    /// pull request the forge never numbered.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub proof: Option<FlowRunProof>,
}
}

wire! {
/// One step of the worker's own plan, as its engine last reported it (`docs/crew-run-page.md`). Redacted, at most 200
/// characters.
pub struct FlowRunStep {
    /// The step as the worker wrote it.
    pub step: String,
    /// The engine whose worker reported the plan.
    pub engine: String,
    /// `pending`, `running` or `completed`.
    pub status: String,
}
}

wire! {
/// The original chat for a follow-up, verified against the task's project.
pub struct FlowRunFollowUp {
    pub thread_id: String,
    pub project_id: String,
}
}

wire! {
/// One work task's run as its own page shows it. A read: no write, no process, no file. It is listed in
/// `orbyn_core::crew::changes::READS`, so Autopilot's rule does not treat it as a change.
pub struct FlowRunPage {
    pub task: String,
    pub crew: String,
    /// Absent when the original chat cannot be verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub follow_up: Option<FlowRunFollowUp>,
    /// The task's stored state.
    pub state: String,
    /// The task has ended: `passed`, `stopped` or `cancelled`.
    pub finished: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub prompt: Option<FlowRunPrompt>,
    /// The checks of the task's latest verification round.
    pub checks: Vec<FlowRunCheck>,
    /// What no check covered, so a pass never implies more than was checked. Empty until the task is final.
    pub not_verified: Vec<String>,
    /// The commit the checks ran on.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub commit: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub pull: Option<FlowRunPull>,
    /// The worker's last plan, at most 30 steps. Absent when its engine reported none: the page never invents one.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub plan: Option<Vec<FlowRunStep>>,
    /// Persistent check definitions saved by a person from this closed task's report. Empty until the task is final.
    #[serde(default)]
    pub added_checks: Vec<FlowRunAddedCheck>,
    /// A list or a check's text was cut at its cap.
    pub truncated: bool,
}
}

wire! {
/// Body of `POST /api/crew/tasks/{id}/checks`: a person's saved persistent check definition for a closed task.
#[serde(deny_unknown_fields)]
pub struct AddTaskCheckBody {
    pub kind: CheckKind,
    pub proves: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub does_not_prove: Option<String>,
    pub params: Value,
}
}

wire! {
/// One persistent check definition saved by a person from a closed task's report (`POST /api/crew/tasks/{id}/checks`).
/// Stored apart from `crew_answer_keys`, `crew_evidence` and `crew_gates`; never re-runs the closed task automatically.
pub struct FlowRunAddedCheck {
    pub id: String,
    pub kind: CheckKind,
    pub proves: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub does_not_prove: Option<String>,
    pub label: String,
    pub created_at: String,
}
}

wire_enum! {
/// Whether a Crew run's stored proof matches this device's signature (`POST /api/crew/flow/runs/{id}/verify`).
pub enum FlowRunVerifyStatus {
    Verified,
    Mismatch,
    Unsigned,
}
}

wire! {
/// Result of verifying a Crew run's signed proof on this device (`POST /api/crew/flow/runs/{id}/verify`).
pub struct FlowRunVerifyResult {
    pub status: FlowRunVerifyStatus,
    /// When the run proof was signed on this device, RFC 3339; present when `status` is `verified`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub signed_at: Option<String>,
}
}
