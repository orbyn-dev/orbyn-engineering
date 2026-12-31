//! Read-only integration between Architectural Intent Debugger and persisted decisions/watchers.

use orbyn_contracts::{
    CrewDecision, CrewDecisionVersion, CrewFeatureHealth, IntentConstraintValue,
    IntentDebugConsumerInput, IntentDebugObservationInput, IntentDebugPremiseInput,
    IntentDebugReport as WireIntentDebugReport, IntentDebugRequest, IntentDecisionArm,
    IntentEpistemicStatus, IntentObligationStatus, IntentObligationVerdict, IntentPremiseStatus,
    IntentPremiseVerdict, IntentRemovalAssessment, IntentSourceCitation, IntentWorkloadMode,
};
use orbyn_crew::intent_debugger::{
    ConstraintValue, ConsumerObligation, DecisionArm, DecisionPremise, DecisionRecord,
    EpistemicKind, IntentDebugReport, ObligationFinding, ObligationStatus, PremiseFinding,
    PremiseStatus, RemovalAssessment, SourceCitation, WorkloadMode, WorkloadObservation,
    investigate_decision,
};

use crate::app::Core;
use crate::error::{CoreError, Result};

#[path = "intent_discover.rs"]
mod intent_discover;
#[cfg(test)]
#[path = "intent_discover_tests.rs"]
mod intent_discover_tests;

const MAX_DEBUG_TEXT_CHARS: usize = 512;

/// Caller-supplied observations and premises for a read-only architectural intent investigation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InvestigateDecisionInput {
    /// Target revision under investigation; defaults to the decision version's `origin_revision`.
    pub revision: Option<String>,
    /// Decision premises and observed constraints evaluated against persisted source citations.
    pub premises: Vec<DecisionPremise>,
    /// Optional additional or undocumented consumer obligations not backed by a feature watcher.
    pub extra_consumers: Vec<ConsumerObligation>,
    /// Measured workload observations for this decision and revision.
    pub observations: Vec<WorkloadObservation>,
}

impl Core {
    /// Runs a strictly read-only intent investigation against a live persisted `CrewDecision`
    /// and its bound `CrewFeatureHealth` watchers without mutating or superseding any row.
    pub fn investigate_crew_decision(
        &self,
        project_id: &str,
        decision_id: &str,
        req: InvestigateDecisionInput,
    ) -> Result<IntentDebugReport> {
        let (decision, version, revision) =
            self.load_decision_target(project_id, decision_id, req.revision.as_deref())?;
        let (report, _) = self.run_intent_investigation(
            project_id,
            &decision,
            &version,
            revision,
            req.premises,
            req.extra_consumers,
            req.observations,
        )?;
        Ok(report)
    }

    /// Evaluates a wire [`IntentDebugRequest`] against a persisted `CrewDecision` and returns a
    /// strictly read-only [`WireIntentDebugReport`] with `human_amendment_required: true`.
    pub fn crew_decision_intent_debug(
        &self,
        project_id: &str,
        decision_id: &str,
        req: IntentDebugRequest,
    ) -> Result<WireIntentDebugReport> {
        let (decision, version, mut revision) =
            self.load_decision_target(project_id, decision_id, req.target_revision.as_deref())?;

        if let Some(body_id) = req
            .decision_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && body_id != decision_id
        {
            return Err(CoreError::Invalid(
                "decisionId does not match route decision_id".into(),
            ));
        }

        let project = self.store.project(project_id)?;
        let explicit_revision = req
            .target_revision
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let discovered = intent_discover::discover_project_intent_observations(
            self,
            &project,
            &decision,
            explicit_revision,
        )?;
        if explicit_revision.is_none()
            && let Some(discovered_rev) = discovered.revision.as_deref()
        {
            revision = discovered_rev.to_owned();
        }

        let mut premises: Vec<DecisionPremise> =
            req.premises.into_iter().map(map_premise_in).collect();
        for cand in discovered.premises {
            if !premises.iter().any(|p| p.id == cand.id) {
                premises.push(cand);
            }
        }
        let mut consumers: Vec<ConsumerObligation> = req
            .consumer_obligations
            .into_iter()
            .map(map_consumer_in)
            .collect();
        append_extra_consumers(&mut consumers, discovered.extra_consumers);
        let mut observations: Vec<WorkloadObservation> = req
            .observations
            .into_iter()
            .map(|obs| map_observation_in(&decision.id, &revision, obs))
            .collect();
        for cand in discovered.observations {
            if !observations.iter().any(|o| {
                o.consumer_id == cand.consumer_id
                    && o.check_id == cand.check_id
                    && o.mode == cand.mode
                    && o.arm == cand.arm
            }) {
                observations.push(cand);
            }
        }

        let (report, source_citation) = self.run_intent_investigation(
            project_id,
            &decision,
            &version,
            revision,
            premises,
            consumers,
            observations,
        )?;
        Ok(to_wire_report(
            report,
            source_citation,
            discovered.extra_citations,
            discovered.sources,
        ))
    }

    /// Matches active decisions affected by `changed_paths` and runs read-only
    /// intent debugging with automatically discovered project observations.
    pub fn crew_decisions_auto_debug_for_change(
        &self,
        project_id: &str,
        changed_paths: &[String],
    ) -> Result<Vec<WireIntentDebugReport>> {
        self.decision_access(project_id)?;
        let decisions = self.store.list_decisions(project_id)?;
        let matches = super::intent_trigger::match_intent_debug_trigger(changed_paths, &decisions);
        let mut reports = Vec::with_capacity(matches.len());
        for item in matches {
            let mut req = item.request;
            req.target_revision = None;
            reports.push(self.crew_decision_intent_debug(project_id, &item.decision_id, req)?);
        }
        Ok(reports)
    }

    fn load_decision_target(
        &self,
        project_id: &str,
        decision_id: &str,
        target_revision: Option<&str>,
    ) -> Result<(CrewDecision, CrewDecisionVersion, String)> {
        self.decision_access(project_id)?;

        let decision = self
            .store
            .list_decisions(project_id)?
            .into_iter()
            .find(|d| d.id == decision_id && d.deleted_at.is_none())
            .ok_or_else(|| CoreError::NotFound("decision".into()))?;
        let version = decision
            .current_version
            .clone()
            .ok_or_else(|| CoreError::NotFound("decision version".into()))?;
        let revision = target_revision
            .map(str::trim)
            .filter(|rev| !rev.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| sanitize_required(&version.origin_revision, "unversioned"));
        Ok((decision, version, revision))
    }

    #[allow(clippy::too_many_arguments)]
    fn run_intent_investigation(
        &self,
        project_id: &str,
        decision: &CrewDecision,
        version: &CrewDecisionVersion,
        revision: String,
        raw_premises: Vec<DecisionPremise>,
        extra_consumers: Vec<ConsumerObligation>,
        observations: Vec<WorkloadObservation>,
    ) -> Result<(IntentDebugReport, Option<SourceCitation>)> {
        let watchers = self.store.list_crew_feature_health(project_id)?;
        let mut consumers = project_bound_watchers(&watchers, &decision.id);
        append_extra_consumers(&mut consumers, extra_consumers);

        let source_citation = build_decision_citation(version, &decision.title);
        let premises = raw_premises
            .into_iter()
            .map(|mut premise| {
                if premise.citation.is_none() {
                    premise.citation = source_citation.clone();
                }
                premise
            })
            .collect();

        let record = DecisionRecord {
            decision_id: decision.id.clone(),
            revision,
            rationale: sanitize_allow_empty(&version.rationale),
            source_citation: source_citation.clone(),
            premises,
            consumers,
        };

        let report = investigate_decision(&record, &observations)
            .map_err(|err| CoreError::Invalid(err.to_string()))?;
        if !report.human_amendment_required {
            return Err(CoreError::Internal(
                "intent debugger must require human amendment".into(),
            ));
        }
        Ok((report, source_citation))
    }
}

fn map_citation_in(c: IntentSourceCitation) -> SourceCitation {
    SourceCitation {
        revision: c.revision,
        reference: c.reference,
        excerpt: c.excerpt,
    }
}

fn map_citation_out(c: SourceCitation) -> IntentSourceCitation {
    IntentSourceCitation {
        revision: c.revision,
        reference: c.reference,
        excerpt: c.excerpt,
    }
}

fn map_constraint_in(c: IntentConstraintValue) -> ConstraintValue {
    match c {
        IntentConstraintValue::Limit {
            metric,
            value,
            unit,
            upper_bound,
        } => ConstraintValue::Limit(metric, value, unit, upper_bound),
        IntentConstraintValue::Condition { statement } => ConstraintValue::Condition(statement),
    }
}

fn map_premise_in(p: IntentDebugPremiseInput) -> DecisionPremise {
    DecisionPremise {
        id: p.id,
        description: p.description,
        original_constraint: map_constraint_in(p.original_constraint),
        observed_constraint: p.observed_constraint.map(map_constraint_in),
        citation: p.citation.map(map_citation_in),
    }
}

fn map_consumer_in(c: IntentDebugConsumerInput) -> ConsumerObligation {
    ConsumerObligation {
        consumer_id: c.consumer_id,
        requirement: c.requirement,
        documented: c.documented,
        citation: c.citation.map(map_citation_in),
        check_id: c.check_id,
    }
}

fn map_mode_in(m: IntentWorkloadMode) -> WorkloadMode {
    match m {
        IntentWorkloadMode::OriginalConstraint => WorkloadMode::OriginalConstraint,
        IntentWorkloadMode::RelaxedConstraint => WorkloadMode::RelaxedConstraint,
        IntentWorkloadMode::DisconnectedOffline => WorkloadMode::DisconnectedOffline,
    }
}

fn map_mode_out(m: WorkloadMode) -> IntentWorkloadMode {
    match m {
        WorkloadMode::OriginalConstraint => IntentWorkloadMode::OriginalConstraint,
        WorkloadMode::RelaxedConstraint => IntentWorkloadMode::RelaxedConstraint,
        WorkloadMode::DisconnectedOffline => IntentWorkloadMode::DisconnectedOffline,
    }
}

fn map_arm_in(arm: IntentDecisionArm) -> DecisionArm {
    match arm {
        IntentDecisionArm::WithDecision => DecisionArm::WithDecision,
        IntentDecisionArm::WithoutDecision => DecisionArm::WithoutDecision,
    }
}

fn map_observation_in(
    decision_id: &str,
    revision: &str,
    obs: IntentDebugObservationInput,
) -> WorkloadObservation {
    WorkloadObservation {
        decision_id: decision_id.to_owned(),
        revision: revision.to_owned(),
        consumer_id: obs.consumer_id,
        check_id: obs.check_id,
        mode: map_mode_in(obs.mode),
        arm: map_arm_in(obs.arm),
        passed: obs.passed,
        detail: obs.detail,
    }
}

fn map_epistemic(kind: EpistemicKind) -> IntentEpistemicStatus {
    match kind {
        EpistemicKind::DocumentedFact => IntentEpistemicStatus::DocumentedFact,
        EpistemicKind::MeasuredObservation => IntentEpistemicStatus::MeasuredObservation,
        EpistemicKind::Hypothesis => IntentEpistemicStatus::Hypothesis,
        EpistemicKind::Unknown => IntentEpistemicStatus::Unknown,
    }
}

fn map_premise_verdict(finding: PremiseFinding) -> IntentPremiseVerdict {
    IntentPremiseVerdict {
        premise_id: finding.premise_id,
        status: match finding.status {
            PremiseStatus::Holds => IntentPremiseStatus::Holds,
            PremiseStatus::Obsolete => IntentPremiseStatus::Obsolete,
            PremiseStatus::Unknown => IntentPremiseStatus::Unknown,
        },
        epistemic: map_epistemic(finding.epistemic),
        citation: finding.citation.map(map_citation_out),
        reason: finding.reason,
    }
}

fn map_obligation_verdict(finding: &ObligationFinding) -> IntentObligationVerdict {
    IntentObligationVerdict {
        consumer_id: finding.consumer_id.clone(),
        status: match finding.status {
            ObligationStatus::Blocking => IntentObligationStatus::Blocking,
            ObligationStatus::Satisfied => IntentObligationStatus::Satisfied,
            ObligationStatus::UnknownUnverified => IntentObligationStatus::UnknownUnverified,
        },
        epistemic: map_epistemic(finding.epistemic),
        citation: finding.citation.clone().map(map_citation_out),
        check_id: finding.check_id.clone(),
        failing_modes: finding
            .failing_modes
            .iter()
            .copied()
            .map(map_mode_out)
            .collect(),
        reason: finding.reason.clone(),
    }
}

fn push_citation(citations: &mut Vec<IntentSourceCitation>, maybe: Option<SourceCitation>) {
    if let Some(citation) = maybe.map(map_citation_out)
        && !citations.contains(&citation)
    {
        citations.push(citation);
    }
}

fn to_wire_report(
    report: IntentDebugReport,
    source_citation: Option<SourceCitation>,
    extra_citations: Vec<SourceCitation>,
    auto_discovered_sources: Vec<String>,
) -> WireIntentDebugReport {
    let mut provenance_citations = Vec::new();
    push_citation(&mut provenance_citations, source_citation);
    for cit in extra_citations {
        push_citation(&mut provenance_citations, Some(cit));
    }

    let mut premise_verdicts = Vec::with_capacity(report.premise_findings.len());
    for finding in report.premise_findings {
        push_citation(&mut provenance_citations, finding.citation.clone());
        premise_verdicts.push(map_premise_verdict(finding));
    }

    let mut remaining_obligations = Vec::new();
    let mut unknown_consumers = Vec::new();
    for finding in &report.obligation_findings {
        push_citation(&mut provenance_citations, finding.citation.clone());
        let verdict = map_obligation_verdict(finding);
        match finding.status {
            ObligationStatus::Blocking => remaining_obligations.push(verdict),
            ObligationStatus::UnknownUnverified => {
                if finding.reason != "undocumented or unlisted consumer" {
                    remaining_obligations.push(verdict.clone());
                }
                unknown_consumers.push(verdict);
            }
            ObligationStatus::Satisfied => {}
        }
    }

    let removal_assessment = match report.removal_assessment {
        RemovalAssessment::BlockedByObligations => IntentRemovalAssessment::BlockedByObligations,
        RemovalAssessment::UncertainMissingEvidence => {
            IntentRemovalAssessment::UncertainMissingEvidence
        }
        RemovalAssessment::CandidateForHumanReview => {
            IntentRemovalAssessment::CandidateForHumanReview
        }
    };

    WireIntentDebugReport {
        decision_id: report.decision_id,
        revision: report.revision,
        rationale_status: map_epistemic(report.rationale_epistemic),
        rationale_summary: report.rationale_summary,
        verdict: report.verdict,
        removal_assessment,
        premise_verdicts,
        remaining_obligations,
        unknown_consumers,
        human_amendment_required: true,
        provenance_citations,
        auto_discovered_sources,
    }
}

fn sanitize_allow_empty(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            other => other,
        })
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_DEBUG_TEXT_CHARS)
        .collect()
}

pub(super) fn sanitize_required(raw: &str, fallback: &str) -> String {
    let clean = sanitize_allow_empty(raw);
    if clean.is_empty() {
        sanitize_allow_empty(fallback)
    } else {
        clean
    }
}

pub(super) fn build_decision_citation(
    version: &CrewDecisionVersion,
    decision_title: &str,
) -> Option<SourceCitation> {
    let source_ref = version
        .source_ref_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let excerpt_source = if !version.rationale.trim().is_empty() {
        &version.rationale
    } else {
        &version.rule_summary
    };
    Some(SourceCitation {
        revision: sanitize_required(&version.origin_revision, "unversioned"),
        reference: sanitize_required(source_ref, "source_ref"),
        excerpt: sanitize_required(excerpt_source, decision_title),
    })
}

pub(super) fn watcher_citation(feature: &CrewFeatureHealth) -> Option<SourceCitation> {
    let rev = feature
        .verified_revision
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let reference = feature
        .evidence_uri
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&feature.feature_key);
    Some(SourceCitation {
        revision: sanitize_required(rev, "unverified"),
        reference: sanitize_required(reference, &feature.feature_key),
        excerpt: sanitize_required(
            &format!("{} [{}]", feature.title, feature.health_state.as_str()),
            &feature.feature_key,
        ),
    })
}

fn project_bound_watchers(
    watchers: &[CrewFeatureHealth],
    decision_id: &str,
) -> Vec<ConsumerObligation> {
    let mut out = Vec::new();
    for feature in watchers {
        if !feature
            .bound_decision_ids
            .iter()
            .any(|bound| bound == decision_id)
        {
            continue;
        }
        let citation = watcher_citation(feature);
        let consumer_id = sanitize_required(&feature.feature_key, &feature.id);
        let requirement = sanitize_required(&feature.title, &consumer_id);
        if feature.bound_check_ids.is_empty() {
            out.push(ConsumerObligation {
                consumer_id,
                requirement,
                documented: true,
                citation,
                check_id: None,
            });
        } else {
            for check_id in &feature.bound_check_ids {
                let clean_check = sanitize_allow_empty(check_id);
                out.push(ConsumerObligation {
                    consumer_id: consumer_id.clone(),
                    requirement: requirement.clone(),
                    documented: true,
                    citation: citation.clone(),
                    check_id: (!clean_check.is_empty()).then_some(clean_check),
                });
            }
        }
    }
    out
}

fn append_extra_consumers(consumers: &mut Vec<ConsumerObligation>, extra: Vec<ConsumerObligation>) {
    for candidate in extra {
        let already_bound = consumers.iter().any(|existing| {
            existing.consumer_id == candidate.consumer_id
                && (existing.check_id.is_none() || existing.check_id == candidate.check_id)
        });
        if !already_bound {
            consumers.push(candidate);
        }
    }
}
