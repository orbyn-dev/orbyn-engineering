//! Bridges code-decided `crew/verify` gates and verified independent reviews to
//! `crew_decision_evidence` for the exact tested commit SHA.

use std::collections::HashSet;

use orbyn_contracts::DecisionEvidenceCheckKind;

use super::DecisionResolutionInput;
use crate::app::Core;
use crate::crew::verify::Judgement;
use crate::store::CrewTask;

impl Core {
    pub(crate) fn store_and_link_gate(
        &self,
        task: &CrewTask,
        gate: orbyn_contracts::Gate,
        verdict: Option<&Judgement>,
    ) -> std::result::Result<(), orbyn_contracts::CrewError> {
        let gate_id = gate.id.as_str().to_owned();
        self.store
            .add_crew_object(&task.id, &orbyn_contracts::CrewObject::Gate(gate))
            .map_err(|e| {
                orbyn_contracts::CrewError::new(
                    orbyn_contracts::ErrorCode::InvalidObject,
                    e.public_message(),
                )
            })?;
        if let Some(verdict) = verdict {
            self.link_gate_decision_evidence(task, &gate_id, verdict);
        }
        Ok(())
    }

    pub(crate) fn link_gate_decision_evidence(
        &self,
        task: &CrewTask,
        gate_id: &str,
        verdict: &Judgement,
    ) {
        let Ok(Some(project_id)) = self.store.crew_project_of_task(&task.id) else {
            return;
        };
        self.link_skill_checks(&project_id, task, verdict);
        let Ok(Some(brief)) = self.store.crew_brief(&task.id) else {
            return;
        };
        let owned_paths: Vec<String> = brief
            .files
            .iter()
            .map(|grant| grant.path.as_str().to_owned())
            .collect();
        let mut seen = HashSet::new();
        let input = DecisionResolutionInput {
            project_id: &project_id,
            task_text: brief.outcome.as_str(),
            owned_paths: &owned_paths,
            impacted_symbols: &[],
            current_revision: Some(verdict.commit.as_str()),
        };
        let Ok(resolution) = self.resolve_decisions_for_task(&input, &mut seen) else {
            return;
        };
        if resolution.matches.is_empty() {
            return;
        }
        let version_ids: Vec<String> = resolution
            .matches
            .into_iter()
            .map(|m| m.version_id)
            .collect();
        let check_id = verdict
            .failures
            .first()
            .map(|f| f.id.as_str())
            .unwrap_or("crew_verify");
        let uri = format!("crew://task/{}/gate/{gate_id}", task.id);
        if let Err(error) = self.record_verification_decision_evidence(
            &project_id,
            &version_ids,
            check_id,
            DecisionEvidenceCheckKind::ProjectTest,
            verdict.commit.as_str(),
            verdict.passed(),
            Some(&uri),
        ) {
            tracing::debug!(
                %error,
                task_id = %task.id,
                "could not link crew_verify gate evidence to project decisions"
            );
        }
    }

    pub(in crate::crew) fn record_review_and_link(
        &self,
        active: &crate::crew::channel_runner::ActiveChannelBotRun,
        task_id: &str,
        commit: &str,
        proof: crate::crew::channel_runner::VerifiedReview,
    ) -> std::result::Result<(), String> {
        let review_id = proof.review_id().to_owned();
        self.crew
            .channels
            .record_verified_review(&active.parent_thread_id, proof)
            .map_err(|err| err.public_message())?;
        self.link_review_decision_evidence(active, &review_id, task_id, commit);
        Ok(())
    }

    pub(crate) fn link_review_decision_evidence(
        &self,
        active: &crate::crew::channel_runner::ActiveChannelBotRun,
        review_id: &str,
        task_id: &str,
        commit: &str,
    ) {
        let project_id = active.project_id.as_str();
        let owned_paths = &active.owned_paths;
        if owned_paths.is_empty() {
            return;
        }
        let mut seen = HashSet::new();
        let input = DecisionResolutionInput {
            project_id,
            task_text: "",
            owned_paths,
            impacted_symbols: &[],
            current_revision: Some(commit),
        };
        match self.resolve_decisions_for_task(&input, &mut seen) {
            Ok(resolution) if !resolution.matches.is_empty() => {
                let version_ids: Vec<String> = resolution
                    .matches
                    .into_iter()
                    .map(|m| m.version_id)
                    .collect();
                let uri = format!("crew://review/{review_id}/task/{task_id}");
                if let Err(error) = self.record_verification_decision_evidence(
                    project_id,
                    &version_ids,
                    "independent_review",
                    DecisionEvidenceCheckKind::ReviewVerdict,
                    commit,
                    true,
                    Some(&uri),
                ) {
                    tracing::debug!(
                        %error,
                        review_id = %review_id,
                        task = %task_id,
                        "could not link independent review approval to project decisions"
                    );
                }
            }
            Ok(_) => {}
            Err(error) => {
                tracing::debug!(
                    %error,
                    review_id = %review_id,
                    "could not resolve project decisions for verified review"
                );
            }
        }
    }
}

/// A gate only speaks for the reporting worker's explicitly keyed obligations.
/// Multiple revisions in one run cannot be attributed unambiguously.
pub(super) fn obligation_ids(name: &str) -> Vec<String> {
    crate::crew::skills::lookup_skill(name)
        .into_iter()
        .flat_map(|spec| 1..=spec.obligations.len())
        .map(|index| format!("skill-{name}-{index}"))
        .collect()
}

fn skill_result(
    ids: &[String],
    checks: &[orbyn_contracts::ResultCheck],
) -> orbyn_contracts::SkillSatisfiedState {
    use orbyn_contracts::{CheckOutcome, SkillSatisfiedState};
    let mut complete = !ids.is_empty();
    for id in ids {
        let mut matches = checks.iter().filter(|check| check.check.as_str() == id);
        let Some(check) = matches.next() else {
            complete = false;
            continue;
        };
        if matches.next().is_some() {
            return SkillSatisfiedState::Unknown;
        }
        match check.outcome {
            CheckOutcome::Fail => return SkillSatisfiedState::Failed,
            CheckOutcome::Pass => {}
            _ => complete = false,
        }
    }
    if complete {
        SkillSatisfiedState::Verified
    } else {
        SkillSatisfiedState::Unknown
    }
}

impl Core {
    fn link_skill_checks(&self, project: &str, task: &CrewTask, verdict: &Judgement) {
        let Ok(Some(binding)) = self.store.crew_run(&task.id) else {
            return;
        };
        let Some(run) = binding.last_report_run else {
            return;
        };
        let Ok(reads) = self.run_skill_reads(&run) else {
            return;
        };
        let mut seen = HashSet::new();
        for entry in &reads {
            if entry.project_id != project
                || entry.obligations.is_empty()
                || !seen.insert(&entry.skill_name)
                || reads.iter().any(|other| {
                    other.skill_name == entry.skill_name
                        && (other.skill_revision != entry.skill_revision
                            || other.obligations != entry.obligations)
                })
            {
                continue;
            }
            let state = skill_result(&entry.obligations, &verdict.checks);
            if let Err(error) =
                self.record_skill_obligation_verdict(&run, project, &entry.skill_name, state)
            {
                tracing::debug!(%error, "could not link keyed skill checks");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::SkillSatisfiedState;

    #[test]
    fn empty_and_missing_checks_never_prove_a_skill() {
        let ids = obligation_ids("how");
        assert!(!ids.is_empty());
        assert_eq!(skill_result(&ids, &[]), SkillSatisfiedState::Unknown);
        assert_eq!(skill_result(&[], &[]), SkillSatisfiedState::Unknown);
        assert!(obligation_ids("unknown-skill").is_empty());
    }

    #[test]
    fn a_generic_pass_or_partial_evidence_cannot_verify_an_obligation() {
        use orbyn_contracts::{CheckOutcome, CrewHash, CrewId, ResultCheck};

        let check = |id: &str, outcome| ResultCheck {
            check: CrewId::new(id.to_owned()).unwrap(),
            evidence: CrewHash::new(format!("sha256:{}", "0".repeat(64))).unwrap(),
            outcome,
        };
        let ids = vec!["one".to_owned(), "two".to_owned()];
        let mut checks = vec![check("generic", CheckOutcome::Pass)];
        assert_eq!(skill_result(&ids, &checks), SkillSatisfiedState::Unknown);
        checks.push(check("one", CheckOutcome::Pass));
        assert_eq!(skill_result(&ids, &checks), SkillSatisfiedState::Unknown);
        checks.push(check("two", CheckOutcome::Pass));
        assert_eq!(skill_result(&ids, &checks), SkillSatisfiedState::Verified);
        checks[2].outcome = CheckOutcome::Fail;
        assert_eq!(skill_result(&ids, &checks), SkillSatisfiedState::Failed);
    }
}
