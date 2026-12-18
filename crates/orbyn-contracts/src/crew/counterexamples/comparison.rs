//! Four-version comparison records: base, A, B and the combined candidate replayed on one
//! schedule, the classification, relevant pair selection and a person's decision.
//!
//! A comparison never promotes itself. Choosing fix 1 or fix 2 is the only answer that records
//! a project decision; accept both, decide later and dismiss never do. A question is only offered
//! when two valid fixes differ observably.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::run::{Confidence, CounterexampleSample, ScheduleOutcome, ViolationKind};
use super::runner::{RunnerIdentity, RunnerSchedule, RunnerTree};
use super::scenario::{CounterexampleFixture, ScenarioItem};

wire! {
/// One version in a four-version comparison: the shared base, A alone, B alone and A + B.
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ComparisonVariant {
    Base,
    A,
    B,
    Combined,
}
}

wire! {
/// One candidate change: a person-supplied identifier, a display label and the repository
/// paths and behavior scopes its change touches. Paths and behaviors only rank relevance.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComparisonCandidate {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub behaviors: Vec<String>,
    /// Optional tree/ref this candidate was built from, for a variant-aware runner. Data only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub revision: Option<String>,
}
}

wire! {
/// One relevant overlapping pair chosen from the candidates.
#[serde(rename_all = "camelCase")]
pub struct SelectedComparisonPair {
    pub a: String,
    pub b: String,
    pub shared_behaviors: Vec<String>,
    pub shared_paths: Vec<String>,
    pub score: u16,
    pub reason: String,
}
}

wire! {
/// The bounded relevance selection over the candidate changes. It is never exhaustive.
#[serde(rename_all = "camelCase")]
pub struct ComparisonPairSelection {
    /// At most four relevant pairs, highest score first.
    pub pairs: Vec<SelectedComparisonPair>,
    /// The pair that was actually replayed (the highest-ranked relevant pair).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub executed: Option<SelectedComparisonPair>,
    pub candidates: u32,
    pub overlapping_pairs: u32,
    pub skipped_unrelated: u32,
    pub truncated: bool,
    pub exhaustive: bool,
}
}

wire! {
/// A version's effective evidence after applying the repeatability rule.
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ComparisonVersionStatus {
    Pass,
    /// Failed with repeatable evidence; safe to attribute or investigate.
    ConfirmedFailure,
    /// Failed once or on an unstable subset; not a confirmed finding.
    UnconfirmedFailure,
    Inconclusive,
}
}

wire! {
/// One version's observed result on the compared schedule.
#[serde(rename_all = "camelCase")]
pub struct ComparisonVersionResult {
    pub variant: ComparisonVariant,
    /// Display label: "Shared base", the candidate's label, or "A + B".
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub candidate_id: Option<String>,
    pub outcome: ScheduleOutcome,
    pub status: ComparisonVersionStatus,
    pub confidence: Confidence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub violation: Option<ViolationKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    pub repeats: u32,
    pub failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub earliest: Option<CounterexampleSample>,
    /// Observed frames of the first replay on the compared schedule, bounded. The paired replay
    /// and every summary render these recorded states; no state is invented.
    #[serde(default)]
    pub timeline: Vec<CounterexampleSample>,
    /// The frozen tree the runner observed for this version, when the runner identifies variants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub observed_tree: Option<RunnerTree>,
}
}

wire! {
/// The four-version classification. Only a repeatable combined-only failure supports an
/// interaction claim; a base failure is labelled pre-existing, never attributed to a change.
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ComparisonClassification {
    Clean,
    PreExisting,
    InvestigateA,
    InvestigateB,
    InvestigateBoth,
    Interaction,
    Inconclusive,
}
}

wire! {
/// Whether the person needs a question, the rule already decides, neither fix is valid, both
/// fixes are visibly equivalent, or the evidence is incomplete.
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ComparisonDecisionOutcome {
    Needed,
    ResolvedByPolicy,
    NeitherValid,
    NoObservableDifference,
    Inconclusive,
}
}

wire! {
/// One visible state in a fix's recorded trace: what a person can see in a sampled frame.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComparisonFrame {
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
}
}

wire! {
/// A fix label and its recorded visible states, consecutive duplicates folded.
#[serde(rename_all = "camelCase")]
pub struct ComparisonTrace {
    pub label: String,
    pub frames: Vec<ComparisonFrame>,
}
}

wire! {
/// The first observable state where two valid fixes differ.
#[serde(rename_all = "camelCase")]
pub struct ComparisonDifference {
    pub index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub first: Option<ComparisonFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub second: Option<ComparisonFrame>,
}
}

wire! {
/// One neutral paired replay: two recorded traces on the same schedule and the state where
/// they first differ. No side is marked preferred; choosing one is the person's decision.
#[serde(rename_all = "camelCase")]
pub struct ComparisonQuestion {
    pub schedule_id: u32,
    /// The requested item key the schedule selects.
    pub target: String,
    pub first: ComparisonTrace,
    pub second: ComparisonTrace,
    pub difference: ComparisonDifference,
}
}

wire! {
/// Whether the person should choose between the two fixes, or why no question is asked.
#[serde(rename_all = "camelCase")]
pub struct ComparisonDecisionReport {
    pub outcome: ComparisonDecisionOutcome,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub question: Option<ComparisonQuestion>,
}
}

wire! {
/// A person's answer to a comparison question.
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ComparisonChoice {
    ChooseFix1,
    ChooseFix2,
    AcceptBoth,
    DecideLater,
    Dismiss,
}
}

wire! {
/// The person's recorded answer. Only choosing fix 1 or fix 2 names a project decision.
#[serde(rename_all = "camelCase")]
pub struct ComparisonAnswer {
    pub choice: ComparisonChoice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
    pub decided_at: String,
    /// The binding project decision created when a behavior was chosen; absent for every other answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rule_decision_id: Option<String>,
    /// The rule the person saved, when one was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rule_summary: Option<String>,
}
}

wire! {
/// The comparison's lifecycle and person-decision state. Freshness (stale) is computed on read,
/// not stored, because it depends on the current checkout and scenario.
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ComparisonState {
    /// Admitted; the four versions are being observed.
    Running,
    /// Two valid fixes differ observably; the person has not answered yet.
    AwaitingDecision,
    /// The person chose "decide later"; the question stays open.
    Deferred,
    /// The person chose fix 1 or fix 2 and a project rule was recorded.
    Decided,
    /// The person accepted both fixes; no rule picks one.
    AcceptedBoth,
    /// The person dismissed the question; no rule was recorded.
    Dismissed,
    /// The four versions were observed and no question is needed.
    NoQuestion,
    /// The observation could not complete (runner failure, timeout, restart); no claim.
    Inconclusive,
}
}

wire! {
/// One four-version comparison record, bound to a scenario version, schedule, candidate changes
/// and the revision it was admitted on.
#[serde(rename_all = "camelCase")]
pub struct CounterexampleComparison {
    pub id: String,
    pub project_id: String,
    pub scenario_id: String,
    pub scenario_version: u32,
    pub scenario_digest: String,
    pub fixture: CounterexampleFixture,
    pub fixture_digest: String,
    pub title: String,
    /// Synthetic items copied from the scenario, so labels stay faithful if it is later revised.
    pub items: Vec<ScenarioItem>,
    /// The app revision the comparison was admitted on, or "runner" for a non-Git project.
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub runner: Option<RunnerIdentity>,
    /// The display question the person answers; present only when a choice is needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub question: Option<String>,
    /// The known check replayed against base, A, B and combined.
    pub schedule: RunnerSchedule,
    /// Wall time the four-version execution took, measured by the core (milliseconds). A
    /// trusted comparison exports this to Reality inside its time budget.
    #[serde(default)]
    #[ts(type = "number")]
    pub elapsed_ms: u64,
    pub candidates: Vec<ComparisonCandidate>,
    pub pair_selection: ComparisonPairSelection,
    /// Base, A, B and combined, in that order, once the schedule ran.
    #[serde(default)]
    pub versions: Vec<ComparisonVersionResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub classification: Option<ComparisonClassification>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub classification_reason: Option<String>,
    /// True only for a repeatable combined-only failure on the compared schedule.
    pub interaction_claim: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub decision: Option<ComparisonDecisionReport>,
    pub state: ComparisonState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub answer: Option<ComparisonAnswer>,
    /// Digest of the immutable comparison evidence; a person's answer names it so a stale
    /// action is refused.
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub finding_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
/// A comparison read with its current freshness and what the person may do now. Freshness is
/// computed from the scenario, checkout revision and project trust at read time.
#[serde(rename_all = "camelCase")]
pub struct CounterexampleComparisonView {
    pub comparison: CounterexampleComparison,
    /// True when the bound scenario version, scenario digest, checkout revision or thread
    /// changed. The old replay stays readable, labelled as needing replay.
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stale_reason: Option<String>,
    /// Choose fix 1 or fix 2 requires current evidence and an answer waiting for the person.
    pub can_choose: bool,
    /// Accept both requires current evidence (it declares both behaviors valid on that replay).
    pub can_accept_both: bool,
    /// Decide later stays available while the question is open, even when the evidence is stale.
    pub can_defer: bool,
    /// Dismiss stays available while the question is open, even when the evidence is stale.
    pub can_dismiss: bool,
}
}

wire! {
/// Start a four-version comparison for the current scenario version. Person-only.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComparisonStart {
    pub scenario_id: String,
    /// Digest of the scenario version to compare; a mismatch is stale.
    pub digest: String,
    /// At least two candidate changes. Only relevant overlapping pairs are compared, at most four.
    pub candidates: Vec<ComparisonCandidate>,
    /// Schedule id from the scenario's generated schedules. Defaults to the reversed-replies
    /// schedule (the known mismatch schedule), else the first schedule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub schedule_id: Option<u32>,
    /// Optional person-written question; a neutral fallback is derived from the paired replay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub question: Option<String>,
    /// Optional finding the comparison belongs to; its Chief thread shows the result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub finding_id: Option<String>,
    /// Optional thread that shows the comparison; defaults to the finding's thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
}
}

wire! {
/// Answer a comparison question. Person-only; a stale digest or an already-answered comparison
/// is refused. Only choosing fix 1 or fix 2 records a project decision.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComparisonDecideRequest {
    /// Digest of the comparison version the person saw.
    pub digest: String,
    pub choice: ComparisonChoice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}
}
