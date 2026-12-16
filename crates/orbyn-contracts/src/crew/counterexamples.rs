//! Counterexamples: executable engineering scenarios, bounded exploration, evidence,
//! findings and playable decisions. A scenario is a small declarative record over an
//! allowlisted, code-owned fixture. No request supplies a program, path, URL, selector,
//! script or executable skill; scenario prose is display text only.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum CounterexampleFixture {
    ReviewsSwitchIdentity,
    IssuesSwitchIdentity,
}
}

wire! {
/// The rule the observer checks on every sampled frame.
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ScenarioRule {
    /// The visible detail heading, body and enabled action targets must belong to the same item.
    /// While loading, a blank panel or the previous item clearly labeled with its own heading and
    /// no enabled actions is allowed even when another row is selected. At completion the
    /// requested item is the visible detail and body and matches the selection.
    Identity,
    /// The requested item must become visible; a legitimate loading frame passes only when it shows no mismatched content.
    Completion,
}
}

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ScenarioCache {
    Cold,
    Warm,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioItem {
    /// Synthetic fixture key, for example `a`.
    pub key: String,
    /// Display label the fixture draws for this item, for example `#41`.
    pub label: String,
    /// Synthetic title the fixture draws.
    pub title: String,
}
}

/// Allowlisted actions. A scenario can only open its surface, select an existing item or wait for one.
///
/// Deserialization is manual so a closed step cannot smuggle fields: `open` takes no other key and
/// `select`/`waitFor` take only `item` (serde's internally tagged unit variant would ignore extras).
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
#[ts(export, export_to = "../../../web/src/generated/")]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScenarioStep {
    Open,
    Select { item: String },
    WaitFor { item: String },
}

impl<'de> Deserialize<'de> for ScenarioStep {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        let object = value.as_object().ok_or_else(|| {
            <D::Error as serde::de::Error>::custom("a scenario step must be an object")
        })?;
        let kind = object
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                <D::Error as serde::de::Error>::custom("a scenario step needs a kind")
            })?;
        match kind {
            "open" => {
                if object.len() != 1 {
                    return Err(<D::Error as serde::de::Error>::custom(
                        "an open step takes no other fields",
                    ));
                }
                Ok(Self::Open)
            }
            "select" | "waitFor" => {
                if object.len() != 2 {
                    return Err(<D::Error as serde::de::Error>::custom(
                        "a select or waitFor step takes only an item",
                    ));
                }
                let item = object
                    .get("item")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| {
                        <D::Error as serde::de::Error>::custom(
                            "a select or waitFor step needs an item",
                        )
                    })?;
                Ok(if kind == "select" {
                    Self::Select {
                        item: item.to_owned(),
                    }
                } else {
                    Self::WaitFor {
                        item: item.to_owned(),
                    }
                })
            }
            _ => Err(<D::Error as serde::de::Error>::custom(
                "unknown scenario step kind",
            )),
        }
    }
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioSpec {
    pub fixture: CounterexampleFixture,
    pub items: Vec<ScenarioItem>,
    pub rule: ScenarioRule,
    pub steps: Vec<ScenarioStep>,
    pub cache: ScenarioCache,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ScenarioOrigin {
    /// Derived from an explicit person correction or a selected message.
    Correction,
    /// Derived from an accepted engineering decision.
    Decision,
    /// Hand-authored by a person.
    Manual,
    /// Derived from a comparison between valid implementations.
    Split,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioSource {
    pub kind: ScenarioOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub decision_id: Option<String>,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ScenarioStatus {
    /// Proposed (for example from a correction); provisional and not yet accepted by a person.
    Draft,
    Active,
    Superseded,
    Retired,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleScenario {
    pub id: String,
    pub project_id: String,
    /// Starts at 1 and increases by one for each revision. Evidence binds the exact version.
    pub version: u32,
    pub title: String,
    pub spec: ScenarioSpec,
    /// Digest of the canonical scenario content (title, spec and fixture digest); a run binds it.
    pub digest: String,
    pub fixture_digest: String,
    pub status: ScenarioStatus,
    pub source: ScenarioSource,
    /// The version that replaced this one, when it was superseded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub superseded_by: Option<u32>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
/// A proposed scenario. A correction-derived draft stays provisional until a person accepts it.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioDraft {
    pub title: String,
    pub spec: ScenarioSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub decision_id: Option<String>,
}
}

wire! {
/// A revision of an existing scenario family. The old version becomes superseded and its evidence is stale.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioRevise {
    pub title: String,
    pub spec: ScenarioSpec,
    /// Digest of the version this revision replaces; a mismatch is stale.
    pub digest: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioDecision {
    /// Digest of the version the person saw.
    pub digest: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioRunStart {
    /// Digest of the scenario version to run.
    pub digest: String,
    /// Optional thread that shows the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
}
}

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ScheduleOutcome {
    Pass,
    Fail,
    Inconclusive,
}
}

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ViolationKind {
    /// The visible detail disagrees with the selected item outside a loading transition, or the
    /// requested item never became the visible detail and body.
    DetailMismatch,
    /// A visible body belongs to a different item than the detail heading, or appears with no heading.
    BodyMismatch,
    /// An enabled action targets another item, is enabled with no heading, or is enabled on the
    /// previous item while another row is selected.
    ActionMismatch,
    /// The requested item never appeared as the visible detail and body (an empty page fails).
    NotCompleted,
    ObserverMissing,
    FixtureError,
    TimedOut,
}
}

wire! {
/// One observed frame. `selected` is the selected row's synthetic key; `detail`, `body` and
/// `actions` identify what the visible detail heading, body and ENABLED actions belong to.
/// A loading frame may omit detail/body/actions (a blank panel), or show the previous item
/// clearly labeled with its own heading and no enabled actions; it passes only when no
/// mismatched content is shown. A blank panel must reach the requested content to pass.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CounterexampleSample {
    pub seq: u32,
    pub t_ms: u64,
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selected: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub body: Option<String>,
    #[serde(default)]
    pub actions: Vec<String>,
    pub loading: bool,
    pub completed: bool,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct ScheduleSummary {
    pub id: u32,
    pub label: String,
    pub cache: ScenarioCache,
    /// Item keys in the order their replies are released.
    pub reply_order: Vec<String>,
    pub steps: u32,
    pub outcome: ScheduleOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub violation: Option<ViolationKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub earliest: Option<CounterexampleSample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    pub samples: u32,
    pub duration_ms: u64,
    pub completed: bool,
}
}

wire! {
/// How strongly the evidence supports the reported failure.
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    /// The reduced sequence failed on all fresh repeats.
    Repeatable,
    /// Some fresh repeats failed and some passed; not a confirmed finding.
    Unstable,
    /// No failure or no usable observation; never a pass.
    Inconclusive,
}
}

wire! {
/// The smallest failing sequence found within the run's reduction budget.
#[serde(rename_all = "camelCase")]
pub struct ReducedFailure {
    pub steps: Vec<ScenarioStep>,
    pub reply_order: Vec<String>,
    pub cache: ScenarioCache,
    pub repeats: u32,
    pub failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub earliest: Option<CounterexampleSample>,
    /// The observed redacted frames of the first failing fresh repeat, bounded; the inline replay
    /// plays these recorded states rather than inventing frames.
    #[serde(default)]
    pub timeline: Vec<CounterexampleSample>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleRunReport {
    pub schedules_planned: u32,
    pub schedules_run: u32,
    pub results: Vec<ScheduleSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reduced: Option<ReducedFailure>,
    pub confidence: Confidence,
    pub budget_ms: u64,
    pub elapsed_ms: u64,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RunStatus {
    Proposed,
    Running,
    Passed,
    Failed,
    Inconclusive,
    Stale,
    Cancelled,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleRun {
    pub id: String,
    pub project_id: String,
    pub scenario_id: String,
    pub scenario_version: u32,
    /// The scenario digest the run was admitted for.
    pub digest: String,
    pub fixture: CounterexampleFixture,
    pub fixture_digest: String,
    /// The app revision checked when the run was admitted (`git rev-parse HEAD`, or `runner` when no checkout applies).
    pub revision: String,
    pub status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub report: Option<CounterexampleRunReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub runner: Option<RunnerIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub finished_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerIdentity {
    pub name: String,
    pub version: String,
    pub digest: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerFixture {
    pub fixture: CounterexampleFixture,
    pub version: String,
    pub digest: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerCapabilities {
    pub name: String,
    pub version: String,
    pub digest: String,
    pub fixtures: Vec<RunnerFixture>,
    pub max_schedules: u32,
    pub budget_ms: u64,
}
}

wire! {
/// One controlled reply the runner applies to an item's read.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerReply {
    pub item: String,
    pub hold_ms: u64,
}
}

wire! {
/// One schedule the engine generated. The runner executes it; it never chooses steps or judges a rule.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerSchedule {
    pub id: u32,
    pub label: String,
    pub steps: Vec<ScenarioStep>,
    pub cache: ScenarioCache,
    pub replies: Vec<RunnerReply>,
    pub seed: u64,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerRequest {
    pub fixture: CounterexampleFixture,
    pub items: Vec<ScenarioItem>,
    pub rule: ScenarioRule,
    pub schedule: RunnerSchedule,
    pub timeout_ms: u64,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerResponse {
    pub ok: bool,
    pub runner: RunnerIdentity,
    pub fixture: CounterexampleFixture,
    pub fixture_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    pub completed: bool,
    #[serde(default)]
    pub samples: Vec<CounterexampleSample>,
    pub duration_ms: u64,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FindingState {
    /// Reproducible failure; no repair owner assigned yet.
    Open,
    /// One repair owner is assigned; the verifier checks the unchanged scenario and an unseen variation.
    Assigned,
    /// The repair was delivered and is being verified.
    Verifying,
    Verified,
    /// The failure was already on the base; it is labelled, not attributed to a bot.
    PreExisting,
    /// Repeated repairs did not resolve it, or the difference is a product decision for the person.
    Escalated,
    Dismissed,
    /// A relevant input changed; the finding must be replayed before it can be trusted again.
    Stale,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepairAssignment {
    /// The one bot responsible for the repair.
    pub owner_bot_id: String,
    /// A different bot or lane that verifies independently; never the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub verifier_bot_id: Option<String>,
    /// The Crew task created for the repair, when one was linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
    pub assigned_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleFinding {
    pub id: String,
    pub project_id: String,
    pub scenario_id: String,
    pub scenario_version: u32,
    /// The scenario digest the finding's run was admitted for.
    pub scenario_digest: String,
    pub run_id: String,
    /// Stable identity digest of this finding (project, scenario version, scenario digest and run);
    /// a person's decision or verification names it so a stale action is refused.
    pub digest: String,
    pub title: String,
    pub state: FindingState,
    pub confidence: Confidence,
    pub violation: ViolationKind,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub earliest: Option<CounterexampleSample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reduced: Option<ReducedFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub assignment: Option<RepairAssignment>,
    /// Failed repair cycles observed for this finding; the loop guard escalates at the configured limit.
    pub attempts: u32,
    pub source_revision: String,
    /// The Chief thread that shows the finding inline, when the run belonged to one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssignRepairRequest {
    pub owner_bot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub verifier_bot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindingDecision {
    /// Digest of the finding version the person acted on.
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindingVerdict {
    /// Digest of the finding version checked.
    pub digest: String,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleRunnerStatus {
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub capabilities: Option<RunnerCapabilities>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleProject {
    pub enabled: bool,
    pub runner: CounterexampleRunnerStatus,
    pub scenarios: Vec<CounterexampleScenario>,
    pub runs: Vec<CounterexampleRun>,
    pub findings: Vec<CounterexampleFinding>,
}
}
