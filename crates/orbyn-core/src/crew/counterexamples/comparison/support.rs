//! Wire conversion, validation, digest and read-view rules for four-version comparisons.

use orbyn_contracts::{
    ComparisonCandidate, ComparisonClassification, ComparisonDecisionOutcome,
    ComparisonDecisionReport, ComparisonDifference, ComparisonFrame, ComparisonPairSelection,
    ComparisonQuestion, ComparisonState, ComparisonTrace, ComparisonVersionResult,
    ComparisonVersionStatus, CounterexampleComparison, CounterexampleComparisonView,
    RunnerCandidate, RunnerIdentity, RunnerVariant, ScenarioItem, SelectedComparisonPair,
};
use orbyn_crew::counterexamples::{
    Classification as EngineClassification, Confidence as EngineConfidence,
    DecisionOutcome as EngineDecisionOutcome, DecisionQuestion as EngineDecisionQuestion,
    DecisionReport as EngineDecisionReport, PairSelection as EnginePairSelection,
    SelectedPair as EngineSelectedPair, Trace as EngineTrace, Version as EngineVersion,
    VisibleFrame as EngineVisibleFrame,
};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::sha256_hex;

/// The display label of an item key; the key itself when the scenario does not name it.
pub(super) fn label_for(items: &[ScenarioItem], key: &str) -> String {
    items
        .iter()
        .find(|item| item.key == key)
        .map(|item| item.label.clone())
        .unwrap_or_else(|| key.to_owned())
}

/// Redacts, trims and bounds one display line. Rejects control characters and secrets.
pub(super) fn clean_text(
    core: &Core,
    text: &str,
    max: usize,
    field: &str,
    allow_empty: bool,
) -> Result<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        if allow_empty {
            return Ok(String::new());
        }
        return Err(CoreError::Invalid(format!("{field} cannot be empty.")));
    }
    if trimmed.chars().count() > max {
        return Err(CoreError::Invalid(format!(
            "Use at most {max} characters for {field}."
        )));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(CoreError::Invalid(format!(
            "{field} contains unsupported control characters."
        )));
    }
    if crate::crew::guard::find_secret(&serde_json::json!(trimmed)).is_some()
        || !crate::redaction::Redactor::locked()
            .spans(trimmed)
            .is_empty()
    {
        return Err(CoreError::Invalid(format!(
            "{field} cannot contain secrets or credentials."
        )));
    }
    Ok(core.display_redactor()?.dotted(trimmed))
}

/// A candidate identifier: a short stable handle, never free text.
pub(super) fn clean_candidate_id(id: &str) -> Result<String> {
    let id = id.trim();
    if id.is_empty() {
        return Err(CoreError::Invalid(
            "A candidate needs an identifier.".into(),
        ));
    }
    if id.chars().count() > 64 {
        return Err(CoreError::Invalid(
            "Use at most 64 characters for a candidate identifier.".into(),
        ));
    }
    let valid = id.chars().enumerate().all(|(index, c)| {
        if index == 0 {
            c.is_ascii_alphanumeric()
        } else {
            c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'
        }
    });
    if !valid {
        return Err(CoreError::Invalid(
            "A candidate identifier uses letters, digits, '.', '-' or '_' and starts with a letter or digit.".into(),
        ));
    }
    Ok(id.to_owned())
}

/// One repository-relative path used only to rank relevance and scope the saved rule.
pub(super) fn clean_path(core: &Core, text: &str) -> Result<String> {
    let path = clean_text(core, text, 160, "a candidate path", false)?;
    // Normalize Windows separators before checking, so `..\\..\\x`, `C:\\x` and UNC paths cannot
    // slip past a Unix-only check and become decision scopes.
    let normalized = path.replace('\\', "/");
    let path = normalized.trim_start_matches("./");
    let drive = path.as_bytes().get(1) == Some(&b':');
    if path.is_empty() || path.starts_with('/') || drive || path.split('/').any(|part| part == "..")
    {
        return Err(CoreError::Invalid(
            "Candidate paths are repository-relative and cannot escape the repository.".into(),
        ));
    }
    Ok(path.to_owned())
}

pub(super) fn clean_behavior(core: &Core, text: &str) -> Result<String> {
    clean_text(core, text, 80, "a candidate behavior", false)
}

/// Validates the candidate changes from a start request. At least two and at most eight, with
/// unique identifiers; display lines are redacted and bounded.
pub(super) fn clean_candidates(
    core: &Core,
    candidates: &[ComparisonCandidate],
) -> Result<Vec<ComparisonCandidate>> {
    if candidates.len() < 2 {
        return Err(CoreError::Invalid(
            "A comparison needs at least two candidate changes.".into(),
        ));
    }
    if candidates.len() > 8 {
        return Err(CoreError::Invalid(
            "A comparison accepts at most eight candidate changes.".into(),
        ));
    }
    let mut cleaned: Vec<ComparisonCandidate> = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let id = clean_candidate_id(&candidate.id)?;
        if cleaned.iter().any(|one| one.id == id) {
            return Err(CoreError::Invalid(
                "Candidate identifiers must be unique in a comparison.".into(),
            ));
        }
        let label = clean_text(core, &candidate.label, 80, "a candidate label", false)?;
        if candidate.paths.len() > 64 || candidate.behaviors.len() > 32 {
            return Err(CoreError::Invalid(
                "A candidate names at most 64 paths and 32 behaviors.".into(),
            ));
        }
        let mut paths = Vec::with_capacity(candidate.paths.len());
        for path in &candidate.paths {
            paths.push(clean_path(core, path)?);
        }
        let mut behaviors = Vec::with_capacity(candidate.behaviors.len());
        for behavior in &candidate.behaviors {
            behaviors.push(clean_behavior(core, behavior)?);
        }
        // A variant runner chooses a checkout from its own person-configured map; the revision is
        // the only frozen reference the comparison can check the observed tree against, so it is
        // required and cannot be a reserved non-revision value.
        let Some(raw_revision) = candidate
            .revision
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Err(CoreError::Invalid(
                "Each comparison candidate needs a frozen revision so the observed tree can be checked.".into(),
            ));
        };
        let revision = clean_text(core, raw_revision, 128, "a candidate revision", false)?;
        if matches!(revision.as_str(), "runner" | "unknown") {
            return Err(CoreError::Invalid(
                "A candidate revision must be a frozen commit or ref, not 'runner' or 'unknown'."
                    .into(),
            ));
        }
        cleaned.push(ComparisonCandidate {
            id,
            label,
            paths,
            behaviors,
            revision: Some(revision),
        });
    }
    Ok(cleaned)
}

/// The runner-side variant description for one slot and the selected pair.
pub(super) fn runner_variant(
    slot: EngineVersion,
    base_revision: &str,
    a: &ComparisonCandidate,
    b: &ComparisonCandidate,
) -> RunnerVariant {
    let wire_slot = match slot {
        EngineVersion::Base => orbyn_contracts::ComparisonVariant::Base,
        EngineVersion::A => orbyn_contracts::ComparisonVariant::A,
        EngineVersion::B => orbyn_contracts::ComparisonVariant::B,
        EngineVersion::Combined => orbyn_contracts::ComparisonVariant::Combined,
    };
    RunnerVariant {
        slot: wire_slot,
        base_revision: base_revision.to_owned(),
        a: RunnerCandidate {
            id: a.id.clone(),
            revision: a.revision.clone(),
        },
        b: RunnerCandidate {
            id: b.id.clone(),
            revision: b.revision.clone(),
        },
    }
}

pub(super) fn wire_selected_pair(pair: &EngineSelectedPair) -> SelectedComparisonPair {
    SelectedComparisonPair {
        a: pair.a.clone(),
        b: pair.b.clone(),
        shared_behaviors: pair.shared_behaviors.clone(),
        shared_paths: pair.shared_paths.clone(),
        score: pair.score,
        reason: pair.reason.clone(),
    }
}

pub(super) fn wire_pair_selection(
    selection: &EnginePairSelection,
    executed: &EngineSelectedPair,
) -> ComparisonPairSelection {
    ComparisonPairSelection {
        pairs: selection.pairs.iter().map(wire_selected_pair).collect(),
        executed: Some(wire_selected_pair(executed)),
        candidates: u32::try_from(selection.candidates).unwrap_or(u32::MAX),
        overlapping_pairs: u32::try_from(selection.overlapping_pairs).unwrap_or(u32::MAX),
        skipped_unrelated: u32::try_from(selection.skipped_unrelated).unwrap_or(u32::MAX),
        truncated: selection.truncated,
        exhaustive: selection.exhaustive,
    }
}

pub(super) fn wire_classification(value: EngineClassification) -> ComparisonClassification {
    match value {
        EngineClassification::Clean => ComparisonClassification::Clean,
        EngineClassification::PreExisting => ComparisonClassification::PreExisting,
        EngineClassification::InvestigateA => ComparisonClassification::InvestigateA,
        EngineClassification::InvestigateB => ComparisonClassification::InvestigateB,
        EngineClassification::InvestigateBoth => ComparisonClassification::InvestigateBoth,
        EngineClassification::Interaction => ComparisonClassification::Interaction,
        EngineClassification::Inconclusive => ComparisonClassification::Inconclusive,
    }
}

pub(super) fn wire_decision_outcome(value: EngineDecisionOutcome) -> ComparisonDecisionOutcome {
    match value {
        EngineDecisionOutcome::Needed => ComparisonDecisionOutcome::Needed,
        EngineDecisionOutcome::ResolvedByPolicy => ComparisonDecisionOutcome::ResolvedByPolicy,
        EngineDecisionOutcome::NeitherValid => ComparisonDecisionOutcome::NeitherValid,
        EngineDecisionOutcome::NoObservableDifference => {
            ComparisonDecisionOutcome::NoObservableDifference
        }
        EngineDecisionOutcome::Inconclusive => ComparisonDecisionOutcome::Inconclusive,
    }
}

/// Applies the engine's repeatability rule to one version's first observation and repeats.
pub(super) fn version_status(
    outcome: orbyn_contracts::ScheduleOutcome,
    confidence: EngineConfidence,
) -> ComparisonVersionStatus {
    use orbyn_contracts::ScheduleOutcome;
    match outcome {
        ScheduleOutcome::Pass => match confidence {
            EngineConfidence::Unstable | EngineConfidence::Repeatable => {
                ComparisonVersionStatus::Inconclusive
            }
            EngineConfidence::Inconclusive => ComparisonVersionStatus::Pass,
        },
        ScheduleOutcome::Fail => match confidence {
            EngineConfidence::Repeatable => ComparisonVersionStatus::ConfirmedFailure,
            _ => ComparisonVersionStatus::UnconfirmedFailure,
        },
        ScheduleOutcome::Inconclusive => ComparisonVersionStatus::Inconclusive,
    }
}

pub(super) fn wire_frame(frame: &EngineVisibleFrame) -> ComparisonFrame {
    ComparisonFrame {
        selected: frame.selected.clone(),
        detail: frame.detail.clone(),
        body: frame.body.clone(),
        actions: frame.actions.clone(),
        loading: frame.loading,
    }
}

pub(super) fn wire_trace(trace: &EngineTrace) -> ComparisonTrace {
    ComparisonTrace {
        label: trace.label.clone(),
        frames: trace.frames.iter().map(wire_frame).collect(),
    }
}

pub(super) fn wire_question(question: &EngineDecisionQuestion) -> ComparisonQuestion {
    ComparisonQuestion {
        schedule_id: question.schedule_id,
        target: question.target.clone(),
        first: wire_trace(&question.first),
        second: wire_trace(&question.second),
        difference: ComparisonDifference {
            index: u32::try_from(question.difference.index).unwrap_or(u32::MAX),
            first: question.difference.first.as_ref().map(wire_frame),
            second: question.difference.second.as_ref().map(wire_frame),
        },
    }
}

pub(super) fn wire_decision_report(report: &EngineDecisionReport) -> ComparisonDecisionReport {
    ComparisonDecisionReport {
        outcome: wire_decision_outcome(report.outcome),
        reason: report.reason.clone(),
        question: report.question.as_ref().map(wire_question),
    }
}

/// A neutral fallback question when the person did not write one. It names the two recorded fix
/// labels and the selected item; it never prefers a side.
pub(super) fn fallback_question(
    items: &[ScenarioItem],
    target: &str,
    first_label: &str,
    second_label: &str,
) -> String {
    let target = label_for(items, target);
    format!(
        "Which should happen when {target} is selected: \u{201c}{first_label}\u{201d} or \u{201c}{second_label}\u{201d}?"
    )
}

/// SHA-256 over the immutable comparison evidence: scenario version, candidates, schedule, the
/// four results and the question. Answers, state and timestamps are excluded.
pub(super) fn comparison_digest(record: &CounterexampleComparison) -> String {
    let identity = serde_json::to_vec(&(
        (
            "orbyn-counterexample-comparison-v1",
            &record.project_id,
            &record.scenario_id,
            record.scenario_version,
            &record.scenario_digest,
            &record.fixture,
            &record.fixture_digest,
            &record.items,
            &record.candidates,
            &record.schedule,
        ),
        (
            &record.pair_selection,
            &record.versions,
            &record.classification,
            &record.classification_reason,
            record.interaction_claim,
            &record.decision,
            &record.question,
            &record.revision,
            &record.runner,
            &record.finding_id,
        ),
    ))
    .unwrap_or_default();
    sha256_hex(&identity)
}

/// Computes the read view: freshness and what the person may do now. A stale question blocks
/// choosing fix 1, fix 2 and accept both, while decide later and dismiss remain available.
pub(super) fn view(
    record: CounterexampleComparison,
    stale_reason: Option<String>,
) -> CounterexampleComparisonView {
    let open = matches!(
        record.state,
        ComparisonState::AwaitingDecision | ComparisonState::Deferred
    );
    let has_question = record.question.is_some()
        && record
            .decision
            .as_ref()
            .is_some_and(|decision| decision.outcome == ComparisonDecisionOutcome::Needed);
    let fresh = stale_reason.is_none();
    let can_choose = open && has_question && fresh;
    let can_defer = open && has_question;
    CounterexampleComparisonView {
        comparison: record,
        stale: !fresh,
        stale_reason,
        can_choose,
        can_accept_both: can_choose,
        can_defer,
        can_dismiss: can_defer,
    }
}

/// Builds a placeholder version for a slot that could not be observed. Never a pass.
pub(super) fn unobserved_version(
    variant: orbyn_contracts::ComparisonVariant,
    label: String,
    candidate_id: Option<String>,
    reason: String,
) -> ComparisonVersionResult {
    ComparisonVersionResult {
        variant,
        label,
        candidate_id,
        outcome: orbyn_contracts::ScheduleOutcome::Inconclusive,
        status: ComparisonVersionStatus::Inconclusive,
        confidence: orbyn_contracts::Confidence::Inconclusive,
        violation: None,
        reason: Some(reason),
        repeats: 0,
        failures: 0,
        earliest: None,
        timeline: Vec::new(),
        observed_tree: None,
    }
}

/// The version labels for the selected pair: base, A, B and combined.
pub(super) fn version_labels(a: &ComparisonCandidate, b: &ComparisonCandidate) -> [String; 4] {
    [
        "Shared base".to_owned(),
        a.label.clone(),
        b.label.clone(),
        format!("{} + {}", a.label, b.label),
    ]
}

/// Whether an observed commit matches a frozen revision. Non-Git projects record `runner`; an
/// empty expectation also skips the check. Short hashes of at least seven characters match a
/// full observed commit by prefix.
pub(super) fn revision_matches(observed: &str, expected: &str) -> bool {
    let expected = expected.trim();
    if expected.is_empty() || expected == "runner" || expected == "unknown" {
        return true;
    }
    observed == expected || (expected.len() >= 7 && observed.starts_with(expected))
}

pub(super) fn runner_identity_still(
    response: &orbyn_contracts::RunnerResponse,
    expected: &RunnerIdentity,
) -> bool {
    response.runner.name == expected.name
        && response.runner.version == expected.version
        && response.runner.digest == expected.digest
}
