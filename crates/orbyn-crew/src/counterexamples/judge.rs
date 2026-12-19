//! Frame-rule judging. A pass needs the requested item to complete with no
//! violation; a frame mismatch is a fail only when the observer saw it, and an
//! incomplete observation is inconclusive and never a pass.
//!
//! The identity rule's frame semantics (shared by both rules; completion only
//! drops the scenario-validation minimum of two different selections):
//! 1. BodyMismatch: a visible body belongs to a different item than the detail
//!    heading, or appears with no heading.
//! 2. ActionMismatch: an enabled action targets another item, is enabled with no
//!    heading, or is enabled for the previous item while another row is selected.
//! 3. DetailMismatch: outside a loading transition, the selected row and the
//!    shown detail disagree. While loading, a blank panel or the previous item
//!    clearly labeled with its own heading and no enabled actions is allowed even
//!    when another row is selected.
//!
//! A completed sample must show the requested item as the selection, detail and
//! body; a run that ends without one is inconclusive (NotCompleted), never a pass
//! and never a finding. This matches the Phase 1 reference judge: an unreached or
//! empty page cannot prove the defect, so uncertainty is preserved.

use serde::{Deserialize, Serialize};

use super::explore::Schedule;
use super::scenario::{Rule, ScenarioSpec};

/// One observed frame. Field names and JSON mirror the contract's
/// `CounterexampleSample`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Sample {
    pub seq: u32,
    pub t_ms: u64,
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default)]
    pub actions: Vec<String>,
    pub loading: bool,
    pub completed: bool,
    /// True when the observer sampled this frame at a DOM-mutation boundary rather than a
    /// frame boundary; the sample keeps the distinction for evidence labelling.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mutation_boundary: bool,
}

impl Sample {
    pub fn new(seq: u32, t_ms: u64, phase: &str) -> Self {
        Self {
            seq,
            t_ms,
            phase: phase.to_owned(),
            selected: None,
            detail: None,
            body: None,
            actions: Vec::new(),
            loading: false,
            completed: false,
            mutation_boundary: false,
        }
    }

    pub fn selected(mut self, key: &str) -> Self {
        self.selected = Some(key.to_owned());
        self
    }

    pub fn detail(mut self, key: &str) -> Self {
        self.detail = Some(key.to_owned());
        self
    }

    pub fn body(mut self, key: &str) -> Self {
        self.body = Some(key.to_owned());
        self
    }

    pub fn actions(mut self, keys: &[&str]) -> Self {
        self.actions = keys.iter().map(|key| (*key).to_owned()).collect();
        self
    }

    pub fn loading(mut self) -> Self {
        self.loading = true;
        self
    }

    pub fn completed(mut self) -> Self {
        self.completed = true;
        self
    }

    pub fn mutation_boundary(mut self) -> Self {
        self.mutation_boundary = true;
        self
    }
}

/// How a run ended at the runner boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Terminal {
    /// The runner finished normally within its budget.
    Completed,
    /// The replay exceeded its time budget before finishing.
    TimedOut,
    /// No observer was attached to the run.
    ObserverMissing,
    /// The fixture did not report or render as expected.
    FixtureError,
}

/// The observation handed to the judge: how the run ended and the frames the
/// observer sampled in order. Samples are ordered by `seq`; a runner may hand
/// them over in any order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    pub terminal: Terminal,
    #[serde(default)]
    pub samples: Vec<Sample>,
}

impl Observation {
    pub fn completed(samples: Vec<Sample>) -> Self {
        Self {
            terminal: Terminal::Completed,
            samples,
        }
    }

    pub fn timed_out(samples: Vec<Sample>) -> Self {
        Self {
            terminal: Terminal::TimedOut,
            samples,
        }
    }

    pub fn with_terminal(terminal: Terminal, samples: Vec<Sample>) -> Self {
        Self { terminal, samples }
    }

    /// Samples in observation order (ascending `seq`, stable for equal seq).
    pub fn ordered(&self) -> Vec<&Sample> {
        let mut ordered: Vec<&Sample> = self.samples.iter().collect();
        ordered.sort_by_key(|sample| sample.seq);
        ordered
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    Pass,
    Fail,
    Inconclusive,
}

/// The violation kind carried by a failing or inconclusive result. Names match
/// the contract's `ViolationKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ViolationKind {
    DetailMismatch,
    BodyMismatch,
    ActionMismatch,
    NotCompleted,
    ObserverMissing,
    FixtureError,
    TimedOut,
}

/// The judged result for one schedule. Fields mirror the judge-owned part of the
/// contract's `ScheduleSummary`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleResult {
    pub verdict: Verdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub violation: Option<ViolationKind>,
    /// The earliest violating sample, or the last observed sample on NotCompleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest: Option<Sample>,
    pub samples: u32,
    pub completed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl ScheduleResult {
    pub fn is_pass(&self) -> bool {
        self.verdict == Verdict::Pass
    }

    pub fn is_fail(&self) -> bool {
        self.verdict == Verdict::Fail
    }

    pub fn is_inconclusive(&self) -> bool {
        self.verdict == Verdict::Inconclusive
    }
}

/// Judges one observed run against the scenario's rule. The schedule supplies
/// the requested target (its last selection). Terminal statuses other than
/// Completed always make the result inconclusive: a timed-out, unobserved or
/// broken run can never yield a pass or a finding.
pub fn judge(
    spec: &ScenarioSpec,
    schedule: &Schedule,
    observation: &Observation,
) -> ScheduleResult {
    let samples = u32::try_from(observation.samples.len()).unwrap_or(u32::MAX);
    if spec.validate_schedule_steps(&schedule.steps).is_err() {
        return inconclusive(
            ViolationKind::FixtureError,
            "The schedule does not match the scenario.",
            samples,
            false,
        );
    }
    let Some(target) = schedule.target() else {
        return inconclusive(
            ViolationKind::FixtureError,
            "The schedule has no selected item to observe.",
            samples,
            false,
        );
    };
    let ordered = observation.ordered();
    let completed = ordered.iter().any(|sample| completes(sample, target));

    match observation.terminal {
        Terminal::TimedOut => {
            return inconclusive(
                ViolationKind::TimedOut,
                "The replay timed out before completion.",
                samples,
                completed,
            );
        }
        Terminal::ObserverMissing => {
            return inconclusive(
                ViolationKind::ObserverMissing,
                "No observer recorded the run.",
                samples,
                completed,
            );
        }
        Terminal::FixtureError => {
            return inconclusive(
                ViolationKind::FixtureError,
                "The fixture could not be observed.",
                samples,
                completed,
            );
        }
        Terminal::Completed => {}
    }
    if ordered.is_empty() {
        return inconclusive(
            ViolationKind::ObserverMissing,
            "The run returned no samples.",
            samples,
            false,
        );
    }

    for sample in &ordered {
        if let Some(kind) = violation_in(sample, spec.rule) {
            return ScheduleResult {
                verdict: Verdict::Fail,
                violation: Some(kind),
                earliest: Some((*sample).clone()),
                samples,
                completed,
                reason: Some(violation_reason(kind, sample)),
            };
        }
    }

    if completed {
        return ScheduleResult {
            verdict: Verdict::Pass,
            violation: None,
            earliest: None,
            samples,
            completed: true,
            reason: Some(format!(
                "Every sampled frame satisfied the rule and '{target}' completed."
            )),
        };
    }

    ScheduleResult {
        verdict: Verdict::Inconclusive,
        violation: Some(ViolationKind::NotCompleted),
        earliest: None,
        samples,
        completed: false,
        reason: Some(format!(
            "The run ended without '{target}' shown as the selected detail and body; completion was not observed."
        )),
    }
}

/// The first violation in one sample. Within a sample the order is Body, Action,
/// Detail; across samples the earliest sample wins.
fn violation_in(sample: &Sample, rule: Rule) -> Option<ViolationKind> {
    let (check_detail, check_body, check_actions) = match rule {
        Rule::Identity {
            detail,
            body,
            actions,
        } => (detail, body, actions),
        // Completion uses the same frame checks; it only relaxes the scenario's
        // minimum selection count.
        Rule::Completion => (true, true, true),
        // Preservation and inheritance are strict: a non-loading frame that lost the body
        // (draft or effort) or the detail heading is a visible failure, not only notCompleted.
        Rule::Preservation | Rule::Inheritance => (true, true, true),
    };
    if rule.is_strict() && !sample.loading {
        if check_detail && sample.selected.is_some() && sample.detail.is_none() {
            return Some(ViolationKind::DetailMismatch);
        }
        if check_body && sample.detail.is_some() && sample.body.is_none() {
            return Some(ViolationKind::BodyMismatch);
        }
    }
    if check_body
        && let Some(body) = sample.body.as_deref()
        && sample.detail.as_deref() != Some(body)
    {
        return Some(ViolationKind::BodyMismatch);
    }
    if check_actions && !sample.actions.is_empty() {
        let Some(detail) = sample.detail.as_deref() else {
            return Some(ViolationKind::ActionMismatch);
        };
        if sample.actions.iter().any(|action| action != detail) {
            return Some(ViolationKind::ActionMismatch);
        }
        if let Some(selected) = sample.selected.as_deref()
            && detail != selected
        {
            return Some(ViolationKind::ActionMismatch);
        }
    }
    if check_detail
        && !sample.loading
        && let (Some(selected), Some(detail)) =
            (sample.selected.as_deref(), sample.detail.as_deref())
        && detail != selected
    {
        return Some(ViolationKind::DetailMismatch);
    }
    None
}

/// A completed sample shows the requested item as the selection, detail heading
/// and body; a loading frame or an empty page cannot satisfy it.
fn completes(sample: &Sample, target: &str) -> bool {
    sample.completed
        && sample.selected.as_deref() == Some(target)
        && sample.detail.as_deref() == Some(target)
        && sample.body.as_deref() == Some(target)
}

fn inconclusive(
    kind: ViolationKind,
    reason: &str,
    samples: u32,
    completed: bool,
) -> ScheduleResult {
    ScheduleResult {
        verdict: Verdict::Inconclusive,
        violation: Some(kind),
        earliest: None,
        samples,
        completed,
        reason: Some(reason.to_owned()),
    }
}

fn violation_reason(kind: ViolationKind, sample: &Sample) -> String {
    match kind {
        ViolationKind::BodyMismatch => match (sample.detail.as_deref(), sample.body.as_deref()) {
            (Some(detail), Some(body)) => format!(
                "The visible body belongs to '{body}' while the detail heading names '{detail}'."
            ),
            (None, Some(body)) => {
                format!("A visible body belongs to '{body}' with no detail heading.")
            }
            _ => "The visible body disagrees with the detail heading.".to_owned(),
        },
        ViolationKind::ActionMismatch => match (sample.detail.as_deref(), sample.action_target()) {
            (None, Some(action)) => {
                format!("An enabled action belongs to '{action}' with no detail heading.")
            }
            (Some(detail), Some(action)) if action != detail => format!(
                "An enabled action belongs to '{action}' while the detail heading names '{detail}'."
            ),
            (Some(_), Some(_)) => {
                "An enabled action is shown for the previous item while another row is selected."
                    .to_owned()
            }
            _ => "An enabled action disagrees with the visible detail.".to_owned(),
        },
        ViolationKind::DetailMismatch => format!(
            "The selected row is '{}' while the detail heading names '{}' outside a loading transition.",
            sample.selected.as_deref().unwrap_or("none"),
            sample.detail.as_deref().unwrap_or("none"),
        ),
        ViolationKind::NotCompleted => {
            "The requested item never appeared as the selected detail and body.".to_owned()
        }
        ViolationKind::ObserverMissing => "No observer recorded the run.".to_owned(),
        ViolationKind::FixtureError => "The fixture could not be observed.".to_owned(),
        ViolationKind::TimedOut => "The replay timed out before completion.".to_owned(),
    }
}

impl Sample {
    fn action_target(&self) -> Option<&str> {
        self.actions.first().map(String::as_str)
    }
}
