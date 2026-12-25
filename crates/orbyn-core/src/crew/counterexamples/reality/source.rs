//! The trusted `MeasurementSource` adapter: read-only over the ready binding, comparison,
//! scenario and independent gate receipts. It never executes or does network I/O.
use std::collections::HashSet;
use std::sync::Arc;

use orbyn_contracts::{ComparisonVariant, RealityRunStatus, ScenarioStatus};
use orbyn_store::{RealityBindingState, Store, reality_measurement_digest};

use super::verify::{allowed_classification, allowed_state, stale, version_attempts};
use crate::crew::reality::measured::{
    CandidateMeasurement, MeasurementSource, Measurements, sealed,
};
use crate::error::Result;

/// The trusted, read-only `MeasurementSource` bound to one Reality run. `load` performs no
/// execution or network I/O: it reads the ready binding, comparison, scenario and independent
/// gate receipts, recomputes their digests and refuses anything stale, partial or inconsistent.
pub struct CounterexampleMeasurementSource {
    store: Arc<Store>,
    run_id: String,
}

impl CounterexampleMeasurementSource {
    pub fn new(store: Arc<Store>, run_id: impl Into<String>) -> Self {
        Self {
            store,
            run_id: run_id.into(),
        }
    }
}

impl sealed::TrustedStorage for CounterexampleMeasurementSource {}

impl MeasurementSource for CounterexampleMeasurementSource {
    fn load(&self, project: &str, comparison: &str) -> Result<Measurements> {
        let binding = self
            .store
            .counterexample_reality_binding(project, comparison)?;
        if binding.identity.reality_run_id != self.run_id {
            return Err(stale("The binding belongs to another Reality run."));
        }
        if binding.state != RealityBindingState::Ready {
            return Err(stale(
                "The comparison has not been prepared for Reality import.",
            ));
        }
        let evidence = binding
            .evidence
            .as_ref()
            .ok_or_else(|| stale("The binding has no verified gate evidence."))?;
        let run = self.store.get_reality_run(project, &self.run_id)?;
        let identity = &binding.identity;
        if run.status != RealityRunStatus::Proposed
            || run.project_id != project
            || run.base_revision != identity.base_revision
            || run.fixture_digest != identity.fixture_digest
            || run.created_by != identity.initiated_by
            || run.candidates.len() != identity.mapping.len()
            || run.candidates.len() != 2
        {
            return Err(stale(
                "The Reality run no longer matches the frozen binding.",
            ));
        }
        let comparison_record = self.store.counterexample_comparison(project, comparison)?;
        if comparison_record.digest != identity.comparison_digest
            || comparison_record.digest
                != orbyn_store::counterexample_comparison_digest(&comparison_record)?
            || comparison_record.elapsed_ms != identity.elapsed_ms
            || comparison_record.elapsed_ms == 0
            || comparison_record.error.is_some()
            || !allowed_state(comparison_record.state)
            || !allowed_classification(comparison_record.classification)
            || comparison_record.revision != identity.base_revision
            || comparison_record.fixture_digest != identity.fixture_digest
        {
            return Err(stale("The comparison evidence changed or is incomplete."));
        }
        if comparison_record.elapsed_ms > u64::from(run.time_budget_secs) * 1000 {
            return Err(stale(
                "The measured comparison exceeded the Reality run's time budget.",
            ));
        }
        if identity.spend_cents > run.spend_budget_cents {
            return Err(stale(
                "The measured comparison exceeded the Reality run's spend budget.",
            ));
        }
        let scenario = self
            .store
            .counterexample_scenario(project, &identity.scenario_id, None)?;
        if scenario.version != identity.scenario_version
            || scenario.digest != identity.scenario_digest
            || scenario.status != ScenarioStatus::Active
            || comparison_record.scenario_id != identity.scenario_id
            || comparison_record.scenario_version != identity.scenario_version
            || comparison_record.scenario_digest != identity.scenario_digest
        {
            return Err(stale(
                "The accepted scenario is no longer current for this evidence.",
            ));
        }
        // Every Reality candidate must map one-to-one to the measured pair; no omissions, repeats
        // or extras.
        let mut reality_ids = HashSet::new();
        let mut comparison_ids = HashSet::new();
        for entry in &identity.mapping {
            if !reality_ids.insert(entry.reality_candidate_id.as_str())
                || !comparison_ids.insert(entry.comparison_candidate_id.as_str())
                || !run
                    .candidates
                    .iter()
                    .any(|candidate| candidate.id == entry.reality_candidate_id)
            {
                return Err(stale(
                    "The Reality candidate mapping is ambiguous or incomplete.",
                ));
            }
        }
        let receipts = self
            .store
            .counterexample_gate_receipts(project, comparison)?;
        if receipts.len() != identity.mapping.len()
            || evidence.gate_receipt_digests.len() != identity.mapping.len()
        {
            return Err(stale(
                "Independent gate evidence is missing or was deleted.",
            ));
        }
        let mut candidates = Vec::with_capacity(identity.mapping.len());
        let mut seen_workspaces = HashSet::new();
        for entry in &identity.mapping {
            let receipt = receipts
                .iter()
                .find(|receipt| receipt.candidate_id == entry.reality_candidate_id)
                .ok_or_else(|| stale("An independent gate receipt is missing."))?;
            if !evidence.gate_receipt_digests.contains(&receipt.digest)
                || receipt.reality_run_id != identity.reality_run_id
                || receipt.commit != entry.commit
                || receipt.tree != entry.tree
                || receipt.workspace != entry.workspace
                || receipt.comparison_candidate_id != entry.comparison_candidate_id
                || !seen_workspaces.insert(entry.workspace.as_str())
            {
                return Err(stale(
                    "Independent gate evidence does not match the bound candidates.",
                ));
            }
            let gates = super::gates::gates_for(receipt, &run.criteria)?;
            let variant = if entry.role == "a" {
                ComparisonVariant::A
            } else if entry.role == "b" {
                ComparisonVariant::B
            } else {
                return Err(stale("The binding role is invalid."));
            };
            let version = comparison_record
                .versions
                .iter()
                .find(|version| version.variant == variant)
                .ok_or_else(|| stale("A mapped comparison version is missing."))?;
            if version.candidate_id.as_deref() != Some(entry.comparison_candidate_id.as_str())
                || version.observed_tree.as_ref().is_none_or(|tree| {
                    tree.commit != entry.commit
                        || tree.tree != entry.tree
                        || tree.workspace != entry.workspace
                        || !tree.clean
                })
            {
                return Err(stale(
                    "A mapped version does not match its observed tree or binding.",
                ));
            }
            let (attempts, repeats, failures) =
                version_attempts(version.status, version.repeats, version.failures)?;
            candidates.push(CandidateMeasurement {
                candidate_id: entry.reality_candidate_id.clone(),
                isolated_workspace_id: entry.workspace.clone(),
                commit: entry.commit.clone(),
                tree: entry.tree.clone(),
                clean: true,
                attempts,
                repeats,
                failures,
                gates,
            });
        }
        if candidates.len() != run.candidates.len() || receipts.len() != candidates.len() {
            return Err(stale("The candidate set is incomplete."));
        }
        let digest = reality_measurement_digest(
            &binding,
            &comparison_record.digest,
            &evidence.gate_receipt_digests,
        )?;
        Ok(Measurements {
            project: project.to_owned(),
            comparison: comparison.to_owned(),
            run_id: identity.reality_run_id.clone(),
            initiated_by: identity.initiated_by.clone(),
            base_revision: identity.base_revision.clone(),
            fixture_digest: identity.fixture_digest.clone(),
            digest,
            elapsed_ms: identity.elapsed_ms,
            spend_cents: identity.spend_cents,
            candidates,
        })
    }
}
