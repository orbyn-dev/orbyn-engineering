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
        verdict: &Judgement,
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
        self.link_gate_decision_evidence(task, &gate_id, verdict);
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
        self.crew_channels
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
