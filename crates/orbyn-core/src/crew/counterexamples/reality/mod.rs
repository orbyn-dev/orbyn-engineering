//! Counterexamples ↔ Next-Gen Crew Reality measurement producer.
//!
//! The producer is Core-only and in-process: a settled Counterexamples comparison is explicitly
//! bound to one proposed Reality run, verified by independent gate commands at each candidate's
//! exact commit/tree/workspace, and then imported through `Core::import_reality_measurements`.
//! No HTTP route exposes these types or writes; a caller can only identify existing records.
//!
//! Honest boundary: the runner evidence is functional only. Tests, migration, security,
//! accessibility, offline and numeric metrics come from the separate gate verifier configured
//! by a person, keyed to the same commit and tree. A missing mandatory receipt blocks import; a
//! recorded failing gate remains a failing candidate.
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::now;
use orbyn_contracts::{ComparisonVariant, CrewRealityRun, RealityRunStatus, ScenarioStatus};
use orbyn_store::{
    GateReceipt, RealityBindingIdentity, RealityBindingState, RealityCandidateBinding,
    RealityComparisonBinding, reality_binding_digest,
};

pub mod gates;
mod source;
mod verify;

pub use gates::{GateCommand, GateMetricsCommand, GateProfile, GateProfileValidation};
pub use orbyn_contracts::RealityCandidateMap;
pub use source::CounterexampleMeasurementSource;
pub(super) use verify::{
    allowed_classification, allowed_state, canonical_workspace, digest64, is_ancestor,
    merge_commit_for, object_id, observed_tree, resolve_commit, resolve_tree, stale,
    version_attempts, workspace_state,
};

const MERGE_ORDER: &str = "a_then_b";

impl Core {
    /// Binds a settled comparison and returns the bounded wire summary a Person screen reads.
    pub async fn crew_counterexample_bind_reality_summary(
        &self,
        project: &str,
        run_id: &str,
        comparison_id: &str,
        candidate_map: Vec<RealityCandidateMap>,
    ) -> Result<orbyn_contracts::RealityBindingSummary> {
        let binding = self
            .crew_counterexample_bind_reality(project, run_id, comparison_id, candidate_map)
            .await?;
        Ok(reality_binding_summary(binding))
    }

    /// Explicitly binds one settled Counterexamples comparison to one proposed Reality run.
    /// Validates the one-to-one mapping, frozen refs, merge order and physical isolation before
    /// storing an immutable binding. Independent gate receipts and evidence follow before import.
    pub async fn crew_counterexample_bind_reality(
        &self,
        project: &str,
        run_id: &str,
        comparison_id: &str,
        candidate_map: Vec<RealityCandidateMap>,
    ) -> Result<RealityComparisonBinding> {
        self.counterexample_access(project)?;
        let reality = self.crew_reality_project(project)?;
        let run = reality
            .runs
            .iter()
            .find(|run| run.id == run_id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound("reality_run".into()))?;
        if run.status != RealityRunStatus::Proposed {
            return Err(CoreError::Invalid(
                "Bind a Counterexamples comparison while the Reality run is still proposed.".into(),
            ));
        }
        if run.candidates.len() != 2 {
            return Err(CoreError::Invalid(
                "A measured Counterexamples comparison currently binds exactly two Reality candidates; this run has a different count.".into(),
            ));
        }
        let comparison = self
            .store
            .counterexample_comparison(project, comparison_id)?;
        if comparison.digest != orbyn_store::counterexample_comparison_digest(&comparison)?
            || comparison.error.is_some()
            || !allowed_state(comparison.state)
            || !allowed_classification(comparison.classification)
        {
            return Err(stale(
                "Only a settled, repeat-consistent comparison can be bound to Reality.",
            ));
        }
        let Some(executed) = comparison.pair_selection.executed.as_ref() else {
            return Err(stale("The comparison has no executed candidate pair."));
        };
        if candidate_map.len() != 2 {
            return Err(CoreError::Invalid(
                "The candidate map must name exactly the two measured candidates.".into(),
            ));
        }
        let mut mapped_reality = HashSet::new();
        let mut mapped_comparison = HashSet::new();
        for entry in &candidate_map {
            if !mapped_reality.insert(entry.reality_candidate_id.as_str())
                || !mapped_comparison.insert(entry.comparison_candidate_id.as_str())
                || !run
                    .candidates
                    .iter()
                    .any(|candidate| candidate.id == entry.reality_candidate_id)
                || !comparison
                    .candidates
                    .iter()
                    .any(|candidate| candidate.id == entry.comparison_candidate_id)
            {
                return Err(CoreError::Invalid(
                    "The candidate map must be a one-to-one map of the Reality candidates to the measured pair.".into(),
                ));
            }
        }
        if mapped_comparison != HashSet::from([executed.a.as_str(), executed.b.as_str()]) {
            return Err(CoreError::Invalid(
                "The candidate map must cover exactly the pair that ran (A and B).".into(),
            ));
        }
        let scenario =
            self.store
                .counterexample_scenario(project, &comparison.scenario_id, None)?;
        if scenario.version != comparison.scenario_version
            || scenario.digest != comparison.scenario_digest
            || scenario.status != ScenarioStatus::Active
        {
            return Err(stale("The scenario is no longer current or active."));
        }
        if comparison.fixture_digest != run.fixture_digest
            || scenario.fixture_digest != run.fixture_digest
            || !digest64(&run.fixture_digest)
        {
            return Err(stale(
                "The Reality run's fixture digest does not match the comparison's scenario fixture.",
            ));
        }
        let owner = self.store.project(project)?;
        if !owner.is_git {
            return Err(stale("Reality measurements need a Git project checkout."));
        }
        let root = PathBuf::from(&owner.path);
        let current_revision = self
            .scenario_revision(project, comparison.thread_id.as_deref())
            .await?;
        if !object_id(&current_revision) || current_revision != run.base_revision {
            return Err(stale(
                "The project checkout revision changed; the comparison is stale for the Reality base.",
            ));
        }
        if !object_id(&run.base_revision) {
            return Err(stale(
                "The Reality run's base revision is not a full commit object id.",
            ));
        }
        let base_commit = resolve_commit(&root, &run.base_revision).await?;
        if base_commit != run.base_revision {
            return Err(stale(
                "The Reality run's base revision does not resolve to its frozen commit.",
            ));
        }
        let base_tree = resolve_tree(&root, &base_commit).await?;
        let base_observed = observed_tree(&comparison, ComparisonVariant::Base)?;
        let base_workspace = canonical_workspace(&base_observed.workspace)?;
        if base_observed.commit != base_commit
            || base_observed.tree != base_tree
            || !base_observed.clean
        {
            return Err(stale(
                "The observed base tree does not match the Reality run's frozen base.",
            ));
        }
        let base_state = workspace_state(Path::new(&base_workspace)).await?;
        if base_state.0 != base_commit || base_state.1 != base_tree || !base_state.2 {
            return Err(stale(
                "The base workspace is not the clean frozen base tree.",
            ));
        }
        let mut workspaces = HashSet::from([base_workspace.clone()]);
        let mut mapping = Vec::with_capacity(2);
        let mut commits = HashSet::new();
        let mut branch_commits = BTreeMap::new();
        for entry in &candidate_map {
            let reality_candidate = run
                .candidates
                .iter()
                .find(|candidate| candidate.id == entry.reality_candidate_id)
                .ok_or_else(|| {
                    CoreError::Invalid("The map names an unknown Reality candidate.".into())
                })?;
            let role = if entry.comparison_candidate_id == executed.a {
                "a"
            } else if entry.comparison_candidate_id == executed.b {
                "b"
            } else {
                return Err(CoreError::Invalid(
                    "The map names a comparison candidate that did not run.".into(),
                ));
            };
            let candidate = comparison
                .candidates
                .iter()
                .find(|candidate| candidate.id == entry.comparison_candidate_id)
                .ok_or_else(|| {
                    CoreError::Invalid("The map names an unknown comparison candidate.".into())
                })?;
            let revision = candidate
                .revision
                .as_deref()
                .ok_or_else(|| stale("A mapped comparison candidate has no frozen revision."))?;
            let branch = reality_candidate
                .worktree_branch
                .strip_prefix("refs/heads/")
                .unwrap_or(&reality_candidate.worktree_branch);
            let branch_commit = resolve_commit(&root, &format!("refs/heads/{branch}")).await?;
            let candidate_commit = resolve_commit(&root, revision).await?;
            if branch_commit != candidate_commit {
                return Err(stale(format!(
                    "Reality candidate {} points at another commit than comparison candidate {}.",
                    reality_candidate.id, candidate.id
                )));
            }
            if !commits.insert(candidate_commit.clone()) {
                return Err(stale("Both mapped candidates resolve to the same commit."));
            }
            let candidate_tree = resolve_tree(&root, &branch_commit).await?;
            let variant = if role == "a" {
                ComparisonVariant::A
            } else {
                ComparisonVariant::B
            };
            let observed = observed_tree(&comparison, variant)?;
            let workspace = canonical_workspace(&observed.workspace)?;
            if observed.commit != branch_commit
                || observed.tree != candidate_tree
                || !observed.clean
                || !workspaces.insert(workspace.clone())
            {
                return Err(stale(format!(
                    "The observed tree or workspace for candidate {} does not match its frozen branch, commit and isolation.",
                    reality_candidate.id
                )));
            }
            let workspace_now = workspace_state(Path::new(&workspace)).await?;
            if workspace_now.0 != branch_commit
                || workspace_now.1 != candidate_tree
                || !workspace_now.2
            {
                return Err(stale(format!(
                    "Candidate {} is not clean at its frozen tree in the bound workspace.",
                    reality_candidate.id
                )));
            }
            let declared_worktree_path = match reality_candidate.worktree_path.as_deref() {
                Some(declared) => {
                    let canonical = canonical_workspace(declared)?;
                    if canonical != workspace {
                        return Err(stale(format!(
                            "Candidate {} was measured in a different workspace than its declared worktree path.",
                            reality_candidate.id
                        )));
                    }
                    Some(canonical)
                }
                None => None,
            };
            if !is_ancestor(&root, &base_commit, &branch_commit).await? {
                return Err(stale(format!(
                    "Candidate {} does not descend from the frozen base revision.",
                    reality_candidate.id
                )));
            }
            branch_commits.insert(role, branch_commit.clone());
            mapping.push(RealityCandidateBinding {
                role: role.to_owned(),
                comparison_candidate_id: candidate.id.clone(),
                reality_candidate_id: reality_candidate.id.clone(),
                label: reality_candidate.label.clone(),
                worktree_branch: branch.to_owned(),
                declared_worktree_path,
                commit: branch_commit,
                tree: candidate_tree,
                workspace,
            });
        }
        mapping.sort_by(|left, right| left.role.cmp(&right.role));
        let a_commit = branch_commits
            .get("a")
            .ok_or_else(|| stale("The mapping has no A candidate."))?;
        let b_commit = branch_commits
            .get("b")
            .ok_or_else(|| stale("The mapping has no B candidate."))?;
        let combined = observed_tree(&comparison, ComparisonVariant::Combined)?;
        let combined_commit = combined.commit.clone();
        let combined_tree = combined.tree.clone();
        let combined_workspace = canonical_workspace(&combined.workspace)?;
        if !combined.clean
            || !object_id(&combined_commit)
            || !object_id(&combined_tree)
            || !workspaces.insert(combined_workspace.clone())
        {
            return Err(stale(
                "The observed combined tree or workspace is not distinct and clean.",
            ));
        }
        let combined_now = workspace_state(Path::new(&combined_workspace)).await?;
        if combined_now.0 != combined_commit || combined_now.1 != combined_tree || !combined_now.2 {
            return Err(stale(
                "The combined workspace is not the clean observed combined tree.",
            ));
        }
        if resolve_commit(&root, &combined_commit).await? != combined_commit
            || resolve_tree(&root, &combined_commit).await? != combined_tree
            || !is_ancestor(&root, &base_commit, &combined_commit).await?
            || !is_ancestor(&root, a_commit, &combined_commit).await?
            || !is_ancestor(&root, b_commit, &combined_commit).await?
        {
            return Err(stale(
                "The combined commit is not a merged descendant of the frozen base, A and B.",
            ));
        }
        let merge_commit = merge_commit_for(&root, a_commit, b_commit, &combined_commit).await?;
        // Every version must be a repeat-consistent pass or confirmed failure; the classification
        // rules already reject base failures, interactions and inconclusive combinations.
        for variant in [
            ComparisonVariant::Base,
            ComparisonVariant::A,
            ComparisonVariant::B,
            ComparisonVariant::Combined,
        ] {
            let version = comparison
                .versions
                .iter()
                .find(|version| version.variant == variant)
                .ok_or_else(|| stale("A four-version comparison is incomplete."))?;
            let _ = version_attempts(version.status, version.repeats, version.failures)?;
            if !observed_tree(&comparison, variant)?.clean {
                return Err(stale("A comparison version observed a dirty tree."));
            }
        }
        let elapsed_ms = comparison.elapsed_ms;
        if elapsed_ms == 0 {
            return Err(stale(
                "The comparison did not record a measured elapsed time.",
            ));
        }
        if elapsed_ms > u64::from(run.time_budget_secs) * 1000 {
            return Err(stale(
                "The measured comparison exceeded the Reality run's time budget.",
            ));
        }
        let runner = comparison
            .runner
            .as_ref()
            .ok_or_else(|| stale("The comparison has no pinned runner identity."))?;
        let identity = RealityBindingIdentity {
            project_id: project.to_owned(),
            comparison_id: comparison.id.clone(),
            reality_run_id: run.id.clone(),
            initiated_by: run.created_by.clone(),
            base_revision: run.base_revision.clone(),
            fixture_digest: run.fixture_digest.clone(),
            scenario_id: comparison.scenario_id.clone(),
            scenario_version: comparison.scenario_version,
            scenario_digest: comparison.scenario_digest.clone(),
            runner_name: runner.name.clone(),
            runner_version: runner.version.clone(),
            runner_digest: runner.digest.clone(),
            schedule_id: comparison.schedule.id,
            schedule_label: comparison.schedule.label.clone(),
            merge_order: MERGE_ORDER.to_owned(),
            merge_commit,
            base_commit,
            base_tree,
            base_workspace,
            combined_commit,
            combined_tree,
            combined_workspace,
            mapping,
            elapsed_ms,
            spend_cents: 0,
            comparison_digest: comparison.digest.clone(),
        };
        let binding_digest = reality_binding_digest(&identity)?;
        let at = now();
        let binding = RealityComparisonBinding {
            identity,
            state: RealityBindingState::Bound,
            binding_digest,
            evidence: None,
            created_at: at.clone(),
            updated_at: at,
        };
        self.store.counterexample_insert_reality_binding(&binding)?;
        Ok(binding)
    }

    /// Runs the person-configured independent gates in each mapped candidate's physical
    /// workspace at its exact commit/tree. A failure is recorded false; missing receipts block
    /// import. The pass is independent of the runner and never uses browser observations.
    pub async fn crew_counterexample_verify_gates(
        &self,
        project: &str,
        comparison: &str,
        profile: &GateProfile,
    ) -> Result<Vec<GateReceipt>> {
        gates::verify_gates(self, project, comparison, profile).await
    }

    /// Verifies gates for a comparison that must be bound to this Reality run.
    pub async fn crew_counterexample_verify_gates_for_run(
        &self,
        project: &str,
        run_id: &str,
        comparison: &str,
        profile: &GateProfile,
    ) -> Result<Vec<GateReceipt>> {
        let binding = self.crew_counterexample_reality_binding(project, comparison)?;
        if binding.identity.reality_run_id != run_id {
            return Err(CoreError::Stale(
                "The comparison is bound to another Reality run.".into(),
            ));
        }
        self.crew_counterexample_verify_gates(project, comparison, profile)
            .await
    }

    /// Re-checks the frozen binding, current scenario, budgets and complete independent gate
    /// receipts, then marks the binding ready for import. Idempotent once ready.
    pub async fn crew_counterexample_prepare_reality_import(
        &self,
        project: &str,
        comparison: &str,
    ) -> Result<RealityComparisonBinding> {
        self.counterexample_access(project)?;
        let binding = self
            .store
            .counterexample_reality_binding(project, comparison)?;
        if binding.state == RealityBindingState::Ready {
            return Ok(binding);
        }
        let identity = &binding.identity;
        let run = self
            .store
            .get_reality_run(project, &identity.reality_run_id)?;
        if run.status != RealityRunStatus::Proposed {
            return Err(stale("The Reality run is no longer proposed."));
        }
        let comparison_record = self.store.counterexample_comparison(project, comparison)?;
        if comparison_record.digest != identity.comparison_digest
            || comparison_record.elapsed_ms != identity.elapsed_ms
            || comparison_record.error.is_some()
            || !allowed_state(comparison_record.state)
            || !allowed_classification(comparison_record.classification)
        {
            return Err(stale(
                "The comparison evidence is no longer complete and current.",
            ));
        }
        if identity.elapsed_ms > u64::from(run.time_budget_secs) * 1000 {
            return Err(stale(
                "The measured comparison exceeded the Reality run's time budget.",
            ));
        }
        let scenario = self
            .store
            .counterexample_scenario(project, &identity.scenario_id, None)?;
        if scenario.version != identity.scenario_version
            || scenario.digest != identity.scenario_digest
            || scenario.status != ScenarioStatus::Active
        {
            return Err(stale("The accepted scenario is no longer current."));
        }
        let receipts = self
            .store
            .counterexample_gate_receipts(project, comparison)?;
        if receipts.len() != identity.mapping.len() {
            return Err(stale(
                "Every mapped candidate needs one independent gate receipt.",
            ));
        }
        for entry in &identity.mapping {
            let receipt = receipts
                .iter()
                .find(|receipt| receipt.candidate_id == entry.reality_candidate_id)
                .ok_or_else(|| stale("An independent gate receipt is missing."))?;
            if receipt.commit != entry.commit
                || receipt.tree != entry.tree
                || receipt.workspace != entry.workspace
            {
                return Err(stale(
                    "A gate receipt names another commit, tree or workspace.",
                ));
            }
            let _ = gates::gates_for(receipt, &run.criteria)?;
        }
        self.store
            .counterexample_mark_reality_binding_ready(project, comparison)
    }

    /// Prepares the binding and imports its measured comparison through the trusted Reality
    /// importer. Only this in-process path can import; routes cannot supply scores.
    pub async fn import_counterexample_measurements(
        &self,
        project: &str,
        run_id: &str,
        comparison: &str,
    ) -> Result<CrewRealityRun> {
        self.counterexample_access(project)?;
        let binding = self
            .store
            .counterexample_reality_binding(project, comparison)?;
        if binding.identity.reality_run_id != run_id {
            return Err(stale("The comparison is bound to another Reality run."));
        }
        let _ = self
            .crew_counterexample_prepare_reality_import(project, comparison)
            .await?;
        let source = CounterexampleMeasurementSource::new(self.store.clone(), run_id);
        self.import_reality_measurements(project, run_id, comparison, &source)
            .await
    }

    /// Read-only source for a bound Reality run: use with `import_reality_measurements` after
    /// preparation. The importer calls `load` twice and requires identical snapshots.
    pub fn counterexample_measurement_source(
        &self,
        run_id: &str,
    ) -> CounterexampleMeasurementSource {
        CounterexampleMeasurementSource::new(self.store.clone(), run_id)
    }

    pub fn crew_counterexample_reality_binding(
        &self,
        project: &str,
        comparison: &str,
    ) -> Result<RealityComparisonBinding> {
        self.counterexample_access(project)?;
        self.store
            .counterexample_reality_binding(project, comparison)
    }

    pub fn crew_counterexample_gate_receipts(
        &self,
        project: &str,
        comparison: &str,
    ) -> Result<Vec<GateReceipt>> {
        self.counterexample_access(project)?;
        self.store.counterexample_gate_receipts(project, comparison)
    }

    /// Removes independent gate evidence (expiry/cleanup); a later import refuses until a fresh
    /// comparison is measured and verified.
    pub fn crew_counterexample_remove_gate_receipts(
        &self,
        project: &str,
        comparison: &str,
    ) -> Result<()> {
        self.counterexample_access(project)?;
        self.store
            .counterexample_delete_gate_receipts(project, comparison)
    }
}

fn reality_binding_summary(
    binding: RealityComparisonBinding,
) -> orbyn_contracts::RealityBindingSummary {
    orbyn_contracts::RealityBindingSummary {
        comparison_id: binding.identity.comparison_id,
        reality_run_id: binding.identity.reality_run_id,
        state: match binding.state {
            RealityBindingState::Bound => orbyn_contracts::RealityBindingState::Bound,
            RealityBindingState::Ready => orbyn_contracts::RealityBindingState::Ready,
        },
        binding_digest: binding.binding_digest,
        evidence_digest: binding
            .evidence
            .as_ref()
            .map(|evidence| evidence.evidence_digest.clone()),
        updated_at: binding.updated_at,
    }
}

#[cfg(test)]
mod unit;
