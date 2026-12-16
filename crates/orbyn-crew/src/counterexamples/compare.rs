//! Four-version comparison, relevant pair selection and decision detection.
//!
//! Comparison classifies base, A, B and combined from a frozen common base. Only
//! a repeatable combined-only failure supports an interaction claim; a base
//! failure is labelled pre-existing, not attributed. Pair selection is a
//! relevance filter over overlapping changes, never an exhaustive sweep. A
//! product decision is needed only when two valid fixes differ observably, and a
//! policy that one fix violates resolves the question without asking.

use serde::{Deserialize, Serialize};

use super::explore::Schedule;
use super::judge::{Observation, Sample, ScheduleResult, Verdict, judge};
use super::scenario::ScenarioSpec;
use super::shrink::Confidence;

/// At most four relevant pairs are ever selected for one comparison run.
pub const MAX_PAIR_SELECTIONS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Version {
    Base,
    A,
    B,
    Combined,
}

/// One version's observed result and, when repeats were run, the confidence from
/// repeating its failing schedule. A failure without repeatable evidence never
/// supports an interaction claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VersionResult {
    pub result: ScheduleResult,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeatability: Option<Confidence>,
}

impl VersionResult {
    /// A single observation with no repeat evidence yet.
    pub fn observed(result: ScheduleResult) -> Self {
        Self {
            result,
            repeatability: None,
        }
    }

    /// An observation plus the confidence from repeating its failing schedule.
    pub fn repeated(result: ScheduleResult, repeatability: Confidence) -> Self {
        Self {
            result,
            repeatability: Some(repeatability),
        }
    }
}

/// The four frozen versions compared from one common base.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FourVersion {
    pub base: VersionResult,
    pub a: VersionResult,
    pub b: VersionResult,
    pub combined: VersionResult,
}

/// A version's effective evidence after applying the repeatability rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VersionStatus {
    Pass,
    /// Failed with repeatable evidence; safe to attribute or investigate.
    ConfirmedFailure,
    /// Failed once or on an unstable subset; not a confirmed finding.
    UnconfirmedFailure,
    /// No usable result, or a passing observation whose repeats contradicted it.
    Inconclusive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionStatuses {
    pub base: VersionStatus,
    pub a: VersionStatus,
    pub b: VersionStatus,
    pub combined: VersionStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Classification {
    /// Base, A, B and combined all pass on this schedule.
    Clean,
    /// The shared base already fails repeatably; label it, do not attribute it.
    PreExisting,
    /// A fails repeatably against a passing base; investigate A alone.
    InvestigateA,
    /// B fails repeatably against a passing base; investigate B alone.
    InvestigateB,
    /// Both A and B fail repeatably on their own.
    InvestigateBoth,
    /// Base, A and B pass while A and B together fail repeatably. This is the
    /// only classification that supports an interaction claim.
    Interaction,
    /// Missing, stale, cancelled or unstable evidence; replay before claiming.
    Inconclusive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparisonReport {
    pub classification: Classification,
    pub reason: String,
    pub statuses: VersionStatuses,
}

impl ComparisonReport {
    /// True only for a repeatable combined-only failure.
    pub fn interaction_claim(&self) -> bool {
        self.classification == Classification::Interaction
    }
}

/// Classifies the four frozen versions. A clean result needs all four to pass;
/// a pre-existing result needs a repeatable base failure; an interaction needs
/// passing base, A and B plus a repeatable combined failure.
pub fn compare_versions(four: &FourVersion) -> ComparisonReport {
    let statuses = VersionStatuses {
        base: version_status(&four.base),
        a: version_status(&four.a),
        b: version_status(&four.b),
        combined: version_status(&four.combined),
    };
    let (classification, reason) = if statuses.base == VersionStatus::ConfirmedFailure {
        (
            Classification::PreExisting,
            "The shared base already fails repeatably; label the finding pre-existing instead of attributing it to a change.",
        )
    } else if statuses.base != VersionStatus::Pass {
        (
            Classification::Inconclusive,
            "The shared base has no confirmed pass, so no change can be credited or blamed.",
        )
    } else if statuses.a == VersionStatus::ConfirmedFailure
        && statuses.b == VersionStatus::ConfirmedFailure
    {
        (
            Classification::InvestigateBoth,
            "Each change fails repeatably on its own; investigate both before combining.",
        )
    } else if statuses.a == VersionStatus::ConfirmedFailure {
        (
            Classification::InvestigateA,
            "A fails repeatably against a passing base; investigate A on its own.",
        )
    } else if statuses.b == VersionStatus::ConfirmedFailure {
        (
            Classification::InvestigateB,
            "B fails repeatably against a passing base; investigate B on its own.",
        )
    } else if statuses.a != VersionStatus::Pass || statuses.b != VersionStatus::Pass {
        (
            Classification::Inconclusive,
            "A or B has no confirmed result; an interaction cannot be isolated from this evidence.",
        )
    } else if statuses.combined == VersionStatus::ConfirmedFailure {
        (
            Classification::Interaction,
            "Base, A and B pass, while combining A and B fails repeatably; this supports an interaction claim for this schedule only.",
        )
    } else if statuses.combined == VersionStatus::Pass {
        (
            Classification::Clean,
            "Base, A, B and the combined candidate pass on this schedule.",
        )
    } else {
        (
            Classification::Inconclusive,
            "The combined candidate has no confirmed result; replay before claiming anything.",
        )
    };
    ComparisonReport {
        classification,
        reason: reason.to_owned(),
        statuses,
    }
}

fn version_status(version: &VersionResult) -> VersionStatus {
    match version.result.verdict {
        Verdict::Pass => match version.repeatability {
            Some(Confidence::Unstable) | Some(Confidence::Repeatable) => {
                VersionStatus::Inconclusive
            }
            _ => VersionStatus::Pass,
        },
        Verdict::Fail => match version.repeatability {
            Some(Confidence::Repeatable) => VersionStatus::ConfirmedFailure,
            _ => VersionStatus::UnconfirmedFailure,
        },
        Verdict::Inconclusive => VersionStatus::Inconclusive,
    }
}

/// One candidate change (typically one bot's work): its id, changed repository
/// paths and behavior scopes it touches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CandidateChange {
    pub id: String,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub behaviors: Vec<String>,
}

/// One relevant pair chosen for a four-version comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectedPair {
    pub a: String,
    pub b: String,
    pub shared_behaviors: Vec<String>,
    pub shared_paths: Vec<String>,
    pub score: u16,
    pub reason: String,
}

/// The bounded pair selection. `exhaustive` is always false: unrelated pairs are
/// skipped and the list is capped, so this never claims to cover every pair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairSelection {
    pub pairs: Vec<SelectedPair>,
    pub candidates: usize,
    pub overlapping_pairs: usize,
    pub skipped_unrelated: usize,
    pub truncated: bool,
    pub exhaustive: bool,
}

/// Selects at most `limit` (never more than `MAX_PAIR_SELECTIONS`) relevant
/// overlapping pairs. A pair is relevant when both changes touch a shared
/// behavior scope or a shared behavior-bearing path; lockfiles and generated
/// paths do not count as shared behavior. Ranking is score descending, then
/// shared behaviors, then ids, so output does not depend on input order.
pub fn select_pairs(candidates: &[CandidateChange], limit: usize) -> PairSelection {
    let effective = limit.min(MAX_PAIR_SELECTIONS);
    let mut normalized: Vec<CandidateChange> = candidates
        .iter()
        .filter_map(|candidate| {
            let id = candidate.id.trim();
            if id.is_empty() {
                return None;
            }
            Some(CandidateChange {
                id: id.to_owned(),
                paths: clean(candidate.paths.iter().map(String::as_str)),
                behaviors: clean(candidate.behaviors.iter().map(String::as_str)),
            })
        })
        .collect();
    normalized.sort_by(|left, right| left.id.cmp(&right.id));
    normalized.dedup_by(|left, right| left.id == right.id);

    let count = normalized.len();
    let total_pairs = count.saturating_sub(1) * count / 2;
    let mut overlapping: Vec<SelectedPair> = Vec::new();
    for left in 0..count {
        for right in (left + 1)..count {
            let shared_behaviors =
                intersect(&normalized[left].behaviors, &normalized[right].behaviors);
            let shared_paths = intersect(&normalized[left].paths, &normalized[right].paths)
                .into_iter()
                .filter(|path| expresses_behavior(path))
                .collect::<Vec<_>>();
            if shared_behaviors.is_empty() && shared_paths.is_empty() {
                continue;
            }
            let score =
                u16::try_from(shared_behaviors.len() * 2 + shared_paths.len()).unwrap_or(u16::MAX);
            overlapping.push(SelectedPair {
                a: normalized[left].id.clone(),
                b: normalized[right].id.clone(),
                reason: pair_reason(&shared_behaviors, &shared_paths),
                shared_behaviors,
                shared_paths,
                score,
            });
        }
    }
    overlapping.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| {
                right
                    .shared_behaviors
                    .len()
                    .cmp(&left.shared_behaviors.len())
            })
            .then_with(|| left.a.cmp(&right.a))
            .then_with(|| left.b.cmp(&right.b))
    });
    let overlapping_pairs = overlapping.len();
    let truncated = overlapping_pairs > effective;
    let pairs = overlapping.into_iter().take(effective).collect();
    PairSelection {
        pairs,
        candidates: count,
        overlapping_pairs,
        skipped_unrelated: total_pairs.saturating_sub(overlapping_pairs),
        truncated,
        exhaustive: false,
    }
}

fn clean<'a>(values: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut cleaned: Vec<String> = values
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect();
    cleaned.sort();
    cleaned.dedup();
    cleaned
}

fn intersect(left: &[String], right: &[String]) -> Vec<String> {
    left.iter()
        .filter(|value| right.contains(value))
        .cloned()
        .collect()
}

/// Lockfiles and generated artifacts change together without expressing a shared
/// behavior; such paths do not make a pair relevant on their own.
fn expresses_behavior(path: &str) -> bool {
    !matches!(
        path,
        "Cargo.lock" | "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock"
    ) && !path.starts_with("web/src/generated/")
}

fn pair_reason(behaviors: &[String], paths: &[String]) -> String {
    let mut parts = Vec::new();
    if !behaviors.is_empty() {
        parts.push(format!("shared behavior {}", behaviors.join(", ")));
    }
    if !paths.is_empty() {
        parts.push(format!("shared path {}", paths.join(", ")));
    }
    parts.join("; ")
}

/// One candidate fix's observed run under the paired schedule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FixRun {
    pub label: String,
    pub observation: Observation,
}

/// What a user can actually see in one sampled frame. Timing, sample sequence,
/// phase names and the runner's completion flag are not visible, so two fixes
/// that differ only in timing are not observably different.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VisibleFrame {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default)]
    pub actions: Vec<String>,
    pub loading: bool,
}

/// A fix label and its visible state sequence, consecutive duplicates folded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Trace {
    pub label: String,
    pub frames: Vec<VisibleFrame>,
}

/// The first observable state where two valid fixes differ. `None` means one
/// trace ended before the other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObservableDifference {
    pub index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<VisibleFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second: Option<VisibleFrame>,
}

/// One neutral paired replay and the difference it shows. No side is marked
/// preferred; choosing one is the person's decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionQuestion {
    pub schedule_id: u32,
    pub target: String,
    pub first: Trace,
    pub second: Trace,
    pub difference: ObservableDifference,
}

/// Whether the person needs a question, the rule already decides, neither fix
/// is valid, or the evidence is incomplete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DecisionOutcome {
    /// Two valid fixes differ observably; ask the person with the paired replay.
    Needed,
    /// One fix violates the rule; the policy resolves the difference.
    ResolvedByPolicy,
    /// Neither fix satisfies the rule; fix defects instead of asking.
    NeitherValid,
    /// Both valid and visually equivalent; nothing to ask.
    NoObservableDifference,
    /// Evidence is missing or incomplete; preserve uncertainty.
    Inconclusive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionReport {
    pub outcome: DecisionOutcome,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<DecisionQuestion>,
}

impl DecisionReport {
    pub fn is_needed(&self) -> bool {
        self.outcome == DecisionOutcome::Needed
    }
}

/// Detects whether the person should choose between two candidate fixes. Both
/// are judged against the scenario rule on the same schedule: if either run is
/// inconclusive no question is asked; if one violates the rule the policy
/// already decides; if both pass, the visible state sequences are compared and a
/// question is produced only when they differ observably.
pub fn decision_needed(
    spec: &ScenarioSpec,
    schedule: &Schedule,
    first: &FixRun,
    second: &FixRun,
) -> DecisionReport {
    let first_label = label_or(&first.label, "first fix");
    let second_label = label_or(&second.label, "second fix");
    let first_result = judge(spec, schedule, &first.observation);
    let second_result = judge(spec, schedule, &second.observation);

    if first_result.verdict == Verdict::Inconclusive
        || second_result.verdict == Verdict::Inconclusive
    {
        return report(
            DecisionOutcome::Inconclusive,
            "At least one candidate's observation is incomplete, so there is nothing safe to ask yet.",
            None,
        );
    }
    match (first_result.verdict, second_result.verdict) {
        (Verdict::Pass, Verdict::Pass) => {
            let first_frames = visible_trace(&first.observation);
            let second_frames = visible_trace(&second.observation);
            match first_difference(&first_frames, &second_frames) {
                Some(difference) => {
                    let index = difference.index;
                    let question = DecisionQuestion {
                        schedule_id: schedule.id,
                        target: schedule.target().unwrap_or_default().to_owned(),
                        first: Trace {
                            label: first_label.to_owned(),
                            frames: first_frames,
                        },
                        second: Trace {
                            label: second_label.to_owned(),
                            frames: second_frames,
                        },
                        difference,
                    };
                    report(
                        DecisionOutcome::Needed,
                        &format!(
                            "Both fixes satisfy the rule, but their visible states differ at state {index}."
                        ),
                        Some(question),
                    )
                }
                None => report(
                    DecisionOutcome::NoObservableDifference,
                    "Both fixes satisfy the rule and show the same visible states.",
                    None,
                ),
            }
        }
        (Verdict::Fail, Verdict::Fail) => report(
            DecisionOutcome::NeitherValid,
            "Neither fix satisfies the rule; repair them instead of asking the person to choose.",
            None,
        ),
        (Verdict::Pass, Verdict::Fail) => report(
            DecisionOutcome::ResolvedByPolicy,
            &format!(
                "'{first_label}' satisfies the rule and '{second_label}' does not, so the rule decides; no question for the person."
            ),
            None,
        ),
        (Verdict::Fail, Verdict::Pass) => report(
            DecisionOutcome::ResolvedByPolicy,
            &format!(
                "'{second_label}' satisfies the rule and '{first_label}' does not, so the rule decides; no question for the person."
            ),
            None,
        ),
        _ => report(
            DecisionOutcome::Inconclusive,
            "The candidate observations could not be compared.",
            None,
        ),
    }
}

/// Normalizes an observation into visible states: ordered by sample sequence,
/// consecutive duplicates folded, timing and runner metadata dropped and enabled
/// action targets reduced to a sorted set.
pub fn visible_trace(observation: &Observation) -> Vec<VisibleFrame> {
    let mut frames: Vec<VisibleFrame> = Vec::new();
    for sample in observation.ordered() {
        let frame = visible_frame(sample);
        if frames.last() != Some(&frame) {
            frames.push(frame);
        }
    }
    frames
}

fn visible_frame(sample: &Sample) -> VisibleFrame {
    let mut actions: Vec<String> = sample
        .actions
        .iter()
        .map(|action| action.trim().to_owned())
        .filter(|action| !action.is_empty())
        .collect();
    actions.sort();
    actions.dedup();
    VisibleFrame {
        selected: sample.selected.clone(),
        detail: sample.detail.clone(),
        body: sample.body.clone(),
        actions,
        loading: sample.loading,
    }
}

fn first_difference(
    first: &[VisibleFrame],
    second: &[VisibleFrame],
) -> Option<ObservableDifference> {
    let length = first.len().max(second.len());
    for index in 0..length {
        let left = first.get(index);
        let right = second.get(index);
        if left != right {
            return Some(ObservableDifference {
                index,
                first: left.cloned(),
                second: right.cloned(),
            });
        }
    }
    None
}

fn label_or<'a>(label: &'a str, fallback: &'a str) -> &'a str {
    let label = label.trim();
    if label.is_empty() { fallback } else { label }
}

fn report(
    outcome: DecisionOutcome,
    reason: &str,
    question: Option<DecisionQuestion>,
) -> DecisionReport {
    DecisionReport {
        outcome,
        reason: reason.to_owned(),
        question,
    }
}
