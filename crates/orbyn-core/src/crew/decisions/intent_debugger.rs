//! Read-only integration between Architectural Intent Debugger and persisted decisions/watchers.

use orbyn_contracts::{CrewDecisionVersion, CrewFeatureHealth};
use orbyn_crew::intent_debugger::{
    ConsumerObligation, DecisionPremise, DecisionRecord, IntentDebugReport, SourceCitation,
    WorkloadObservation, investigate_decision,
};

use crate::app::Core;
use crate::error::{CoreError, Result};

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
        self.decision_access(project_id)?;

        let decision = self
            .store
            .list_decisions(project_id)?
            .into_iter()
            .find(|d| d.id == decision_id && d.deleted_at.is_none())
            .ok_or_else(|| CoreError::NotFound("decision".into()))?;
        let version = decision
            .current_version
            .as_ref()
            .ok_or_else(|| CoreError::NotFound("decision version".into()))?;

        let watchers = self.store.list_crew_feature_health(project_id)?;
        let mut consumers = project_bound_watchers(&watchers, &decision.id);
        append_extra_consumers(&mut consumers, req.extra_consumers);

        let source_citation = build_decision_citation(version, &decision.title);
        let revision = req
            .revision
            .as_deref()
            .map(str::trim)
            .filter(|rev| !rev.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| sanitize_required(&version.origin_revision, "unversioned"));

        let premises = req
            .premises
            .into_iter()
            .map(|mut premise| {
                if premise.citation.is_none() {
                    premise.citation = source_citation.clone();
                }
                premise
            })
            .collect();

        let record = DecisionRecord {
            decision_id: decision.id,
            revision,
            rationale: sanitize_allow_empty(&version.rationale),
            source_citation,
            premises,
            consumers,
        };

        let report = investigate_decision(&record, &req.observations)
            .map_err(|err| CoreError::Invalid(err.to_string()))?;
        if !report.human_amendment_required {
            return Err(CoreError::Internal(
                "intent debugger must require human amendment".into(),
            ));
        }
        Ok(report)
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

fn sanitize_required(raw: &str, fallback: &str) -> String {
    let clean = sanitize_allow_empty(raw);
    if clean.is_empty() {
        sanitize_allow_empty(fallback)
    } else {
        clean
    }
}

fn build_decision_citation(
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

fn watcher_citation(feature: &CrewFeatureHealth) -> Option<SourceCitation> {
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
