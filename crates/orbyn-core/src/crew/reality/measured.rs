//! Trusted, in-process bridge for the Counterexamples comparison owner.
//! Never deserialize these types from a route. Callers can identify a comparison,
//! but cannot supply a score, choose a runner or attest to their own results.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::Duration;

use orbyn_contracts::{CrewRealityRun, RealityCandidateStatus, RealityRunStatus};

use super::{Core, CoreError, RecordCandidateEvaluationParams, Result, validate_metrics};
use crate::source_control::git::git_hardened_capped;
use crate::util::{now, parse_time, unix_now};

// Only an adapter reviewed and compiled into Core may attest to a measurement.
pub(crate) mod sealed {
    pub trait TrustedStorage {}
}

/// Implemented by the trusted local evidence owner, never by an engine or a plugin.
/// Load only immutable, still-current records for an accepted scenario, joined to
/// independently executed gates at the exact candidate tree. Refuse ambiguous,
/// stale, cancelled, unconfirmed or partial comparisons, including base/combined.
pub trait MeasurementSource: sealed::TrustedStorage + Sync {
    fn load(&self, project: &str, comparison: &str) -> Result<Measurements>;

    #[cfg(test)]
    fn synthetic_fixture(&self) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Measurements {
    pub project: String,
    pub comparison: String,
    pub run_id: String,
    pub initiated_by: String,
    pub base_revision: String,
    pub fixture_digest: String,
    /// SHA-256 over the closed comparison, schedule, runner, scenario and gate receipts.
    pub digest: String,
    pub elapsed_ms: u64,
    pub spend_cents: u32,
    pub candidates: Vec<CandidateMeasurement>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CandidateMeasurement {
    pub candidate_id: String,
    pub isolated_workspace_id: String,
    pub commit: String,
    pub tree: String,
    pub clean: bool,
    pub attempts: u32,
    pub repeats: u32,
    pub failures: u32,
    /// A separate verifier supplies this. Browser observations cannot fill it.
    pub gates: IndependentGates,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IndependentGates {
    pub commit: String,
    pub tree: String,
    pub digest: String,
    pub tests: bool,
    pub migration: bool,
    pub security: bool,
    pub offline: Option<bool>,
    pub accessibility: Option<bool>,
    pub latency_p95_ms: Option<u32>,
    pub memory_peak_mb: Option<u32>,
    pub metrics: BTreeMap<String, f64>,
}

fn stale() -> CoreError {
    CoreError::Stale("Reality evidence is incomplete, stale or inconsistent.".into())
}

fn digest(s: &str) -> bool {
    let hex = s.strip_prefix("sha256:").unwrap_or(s);
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

fn object_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn check(run: &CrewRealityRun, comparison: &str, batch: &Measurements) -> Result<()> {
    if run.status != RealityRunStatus::Proposed
        || run.project_id != batch.project
        || batch.run_id != run.id
        || batch.initiated_by != run.created_by
        || batch.comparison != comparison
        || batch.base_revision != run.base_revision
        || !object_id(&batch.base_revision)
        || batch.fixture_digest != run.fixture_digest
        || !digest(&batch.fixture_digest)
        || !digest(&batch.digest)
        || batch.elapsed_ms == 0
        || batch.elapsed_ms > u64::from(run.time_budget_secs) * 1000
        || batch.spend_cents > run.spend_budget_cents
        || batch.candidates.len() != run.candidates.len()
    {
        return Err(stale());
    }
    let mut ids = HashSet::new();
    let mut workspaces = HashSet::new();
    let mut trees = HashSet::new();
    let criteria = &run.criteria;
    for c in &batch.candidates {
        let g = &c.gates;
        if !run.candidates.iter().any(|row| row.id == c.candidate_id)
            || !ids.insert(&c.candidate_id)
            || c.isolated_workspace_id.trim().is_empty()
            || !workspaces.insert(c.isolated_workspace_id.trim())
            || !trees.insert(&c.tree)
            || !c.clean
            || !object_id(&c.commit)
            || !object_id(&c.tree)
            || c.commit != g.commit
            || c.tree != g.tree
            || !digest(&g.digest)
            || c.repeats < 3
            || c.attempts.checked_sub(1) != Some(c.repeats)
            || (c.failures != 0 && c.failures != c.attempts)
            || (criteria.require_offline_compatible && g.offline.is_none())
            || (criteria.require_accessibility_passed && g.accessibility.is_none())
            || (criteria.max_latency_p95_ms.is_some() && g.latency_p95_ms.is_none())
            || (criteria.max_memory_peak_mb.is_some() && g.memory_peak_mb.is_none())
        {
            return Err(stale());
        }
        if let Some(key) = criteria.primary_metric.as_deref() {
            let measured = match key {
                "latency_p95_ms" => g.latency_p95_ms.is_some(),
                "memory_peak_mb" => g.memory_peak_mb.is_some(),
                _ => g.metrics.contains_key(key),
            };
            if !measured {
                return Err(stale());
            }
        }
        if validate_metrics(g.metrics.clone())? != g.metrics {
            return Err(stale());
        }
    }
    Ok(())
}

async fn resolve(root: &Path, reference: &str) -> Result<String> {
    let bytes = git_hardened_capped(root, &["rev-parse", "--verify", reference], 128).await?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
}

async fn check_refs(root: &Path, run: &CrewRealityRun, batch: &Measurements) -> Result<()> {
    let base = format!("{}^{{commit}}", run.base_revision);
    if resolve(root, &base).await? != run.base_revision {
        return Err(stale());
    }
    for row in &run.candidates {
        let c = batch
            .candidates
            .iter()
            .find(|c| c.candidate_id == row.id)
            .ok_or_else(stale)?;
        let name = row
            .worktree_branch
            .strip_prefix("refs/heads/")
            .unwrap_or(&row.worktree_branch);
        let reference = format!("refs/heads/{name}^{{commit}}");
        if resolve(root, &reference).await? != c.commit
            || resolve(root, &format!("{}^{{tree}}", c.commit)).await? != c.tree
        {
            return Err(stale());
        }
        git_hardened_capped(
            root,
            &["merge-base", "--is-ancestor", &run.base_revision, &c.commit],
            128,
        )
        .await?;
    }
    Ok(())
}

impl Core {
    /// Called by the trusted local comparison owner once a measured comparison
    /// and its independent gates are available. This never executes repository code.
    pub async fn import_reality_measurements(
        &self,
        project: &str,
        run_id: &str,
        comparison: &str,
        source: &dyn MeasurementSource,
    ) -> Result<CrewRealityRun> {
        self.reality_access(project)?;
        if comparison.is_empty()
            || comparison.len() > 128
            || !comparison
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(stale());
        }
        let run = self.store.get_reality_run(project, run_id)?;
        let deadline =
            parse_time(&run.created_at).ok_or_else(stale)? + i64::from(run.time_budget_secs);
        let remaining = u64::try_from(deadline - unix_now()).map_err(|_| stale())?;
        if remaining == 0 {
            return Err(stale());
        }
        let batch = source.load(project, comparison)?;
        check(&run, comparison, &batch)?;
        let owner = self.store.project(project)?;
        let root = Path::new(&owner.path);
        tokio::time::timeout(
            Duration::from_secs(remaining),
            check_refs(root, &run, &batch),
        )
        .await
        .map_err(|_| stale())??;
        if source.load(project, comparison)? != batch {
            return Err(stale());
        }
        let uri = format!(
            "orbyn://counterexample/comparison/{comparison}@{}",
            batch.digest
        );
        let timestamp = now();
        let entries: Vec<_> = batch
            .candidates
            .iter()
            .map(|c| {
                let g = &c.gates;
                let criteria = &run.criteria;
                let passed = c.failures == 0
                    && g.tests
                    && g.migration
                    && g.security
                    && (!criteria.require_offline_compatible || g.offline == Some(true))
                    && (!criteria.require_accessibility_passed || g.accessibility == Some(true))
                    && criteria
                        .max_latency_p95_ms
                        .is_none_or(|max| g.latency_p95_ms.is_some_and(|v| v <= max))
                    && criteria
                        .max_memory_peak_mb
                        .is_none_or(|max| g.memory_peak_mb.is_some_and(|v| v <= max));
                RecordCandidateEvaluationParams {
                    project_id: project,
                    run_id,
                    candidate_id: &c.candidate_id,
                    base_revision: &batch.base_revision,
                    fixture_digest: &batch.fixture_digest,
                    status: if passed {
                        RealityCandidateStatus::Passed
                    } else {
                        RealityCandidateStatus::Failed
                    },
                    functional_passed: c.failures == 0,
                    existing_tests_passed: g.tests,
                    latency_p95_ms: g.latency_p95_ms,
                    memory_peak_mb: g.memory_peak_mb,
                    migration_compatible: g.migration,
                    offline_compatible: g.offline,
                    accessibility_passed: g.accessibility,
                    security_passed: g.security,
                    evidence_uri: Some(&uri),
                    measured_commit: Some(&c.commit),
                    measured_tree: Some(&c.tree),
                    gate_digest: Some(&g.digest),
                    metrics: &g.metrics,
                    actor: "core:counterexamples",
                    now_ts: &timestamp,
                }
            })
            .collect();
        let evidence = orbyn_store::crew_reality::ImportEvidence::Counterexamples {
            comparison,
            digest: &batch.digest,
        };
        #[cfg(test)]
        let evidence = if source.synthetic_fixture() {
            orbyn_store::crew_reality::ImportEvidence::Fixture
        } else {
            evidence
        };
        self.store
            .record_reality_batch(&entries, deadline, evidence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::reality::tests::{core_with_project, sample_run_request};
    use crate::testing::{git, run_git};

    impl sealed::TrustedStorage for Measurements {}

    impl MeasurementSource for Measurements {
        fn synthetic_fixture(&self) -> bool {
            true
        }

        fn load(&self, _: &str, _: &str) -> Result<Measurements> {
            Ok(self.clone())
        }
    }

    #[tokio::test]
    async fn only_matching_isolated_repeatable_receipts_can_select_a_winner() {
        let (dir, core, project) = core_with_project(true);
        let root = dir.path();
        let rev = |name: &str| {
            String::from_utf8(git(root, &["rev-parse", name]).stdout)
                .unwrap()
                .trim()
                .to_owned()
        };
        run_git(root, &["init", "-b", "main"]);
        run_git(root, &["config", "user.name", "Reality fixture"]);
        run_git(root, &["config", "user.email", "test@example.invalid"]);
        run_git(root, &["commit", "--allow-empty", "-m", "base"]);
        let mut request = sample_run_request(Default::default());
        request.base_revision = rev("HEAD");
        request.fixture_digest = "f".repeat(64);
        for spec in &request.candidates {
            run_git(root, &["checkout", "-b", &spec.worktree_branch, "main"]);
            std::fs::write(root.join("fixture"), &spec.label).unwrap();
            run_git(root, &["add", "fixture"]);
            run_git(root, &["commit", "-m", "candidate"]);
        }
        run_git(root, &["checkout", "main"]);
        let run = core
            .create_reality_run(&project, request, "person")
            .unwrap();
        let mut batch = Measurements {
            project: project.clone(),
            comparison: "comparison".into(),
            run_id: run.id.clone(),
            initiated_by: run.created_by.clone(),
            base_revision: run.base_revision.clone(),
            fixture_digest: run.fixture_digest.clone(),
            digest: "a".repeat(64),
            elapsed_ms: 100,
            spend_cents: 0,
            candidates: vec![],
        };
        for (index, row) in run.candidates.iter().enumerate() {
            let commit = rev(&row.worktree_branch);
            let tree = rev(&format!("{commit}^{{tree}}"));
            batch.candidates.push(CandidateMeasurement {
                candidate_id: row.id.clone(),
                isolated_workspace_id: format!("worker-{index}"),
                commit: commit.clone(),
                tree: tree.clone(),
                clean: true,
                attempts: 4,
                repeats: 3,
                failures: 0,
                gates: IndependentGates {
                    commit,
                    tree,
                    digest: "b".repeat(64),
                    tests: index == 1,
                    migration: true,
                    security: true,
                    offline: None,
                    accessibility: None,
                    latency_p95_ms: None,
                    memory_peak_mb: None,
                    metrics: BTreeMap::new(),
                },
            });
        }
        let mut wrong = batch.clone();
        wrong.run_id = "another-run".into();
        assert!(check(&run, "comparison", &wrong).is_err());
        wrong = batch.clone();
        wrong.candidates[1].isolated_workspace_id = "worker-0".into();
        assert!(check(&run, "comparison", &wrong).is_err());
        wrong = batch.clone();
        wrong.candidates[1].failures = 1;
        assert!(check(&run, "comparison", &wrong).is_err());
        wrong = batch.clone();
        wrong.elapsed_ms = 900_001;
        assert!(check(&run, "comparison", &wrong).is_err());
        wrong = batch.clone();
        wrong.candidates[0].tree = "c".repeat(40);
        wrong.candidates[0].gates.tree = "c".repeat(40);
        assert!(
            core.import_reality_measurements(&project, &run.id, "comparison", &wrong)
                .await
                .is_err()
        );
        let before = core.list_reality_runs(&project).unwrap();
        assert_eq!(before[0].status, RealityRunStatus::Proposed);
        let result = core
            .import_reality_measurements(&project, &run.id, "comparison", &batch)
            .await
            .unwrap();
        assert_eq!(result.candidates[0].status, RealityCandidateStatus::Failed);
        assert!(result.candidates[0].functional_passed);
        assert_eq!(
            result.winning_candidate_id,
            Some(run.candidates[1].id.clone())
        );
        assert!(
            core.import_reality_measurements(&project, &run.id, "comparison", &batch)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn unmeasured_optional_gates_stay_unknown_and_do_not_fail_passing_candidates() {
        let (dir, core, project) = core_with_project(true);
        let root = dir.path();
        let rev = |name: &str| {
            String::from_utf8(git(root, &["rev-parse", name]).stdout)
                .unwrap()
                .trim()
                .to_owned()
        };
        run_git(root, &["init", "-b", "main"]);
        run_git(root, &["config", "user.name", "Reality fixture"]);
        run_git(root, &["config", "user.email", "test@example.invalid"]);
        run_git(root, &["commit", "--allow-empty", "-m", "base"]);
        let mut request = sample_run_request(Default::default());
        request.base_revision = rev("HEAD");
        request.fixture_digest = "f".repeat(64);
        for spec in &request.candidates {
            run_git(root, &["checkout", "-b", &spec.worktree_branch, "main"]);
            std::fs::write(root.join("fixture"), &spec.label).unwrap();
            run_git(root, &["add", "fixture"]);
            run_git(root, &["commit", "-m", "candidate"]);
        }
        run_git(root, &["checkout", "main"]);
        let run = core
            .create_reality_run(&project, request, "person")
            .unwrap();
        let candidates = run
            .candidates
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let commit = rev(&row.worktree_branch);
                let tree = rev(&format!("{commit}^{{tree}}"));
                CandidateMeasurement {
                    candidate_id: row.id.clone(),
                    isolated_workspace_id: format!("w-{index}"),
                    commit: commit.clone(),
                    tree: tree.clone(),
                    clean: true,
                    attempts: 4,
                    repeats: 3,
                    failures: 0,
                    gates: IndependentGates {
                        commit,
                        tree,
                        digest: "b".repeat(64),
                        tests: true,
                        migration: true,
                        security: true,
                        offline: None,
                        accessibility: None,
                        latency_p95_ms: Some(25 + u32::try_from(index).unwrap() * 20),
                        memory_peak_mb: Some(64),
                        metrics: BTreeMap::new(),
                    },
                }
            })
            .collect();
        let batch = Measurements {
            project: project.clone(),
            comparison: "optional-gates".into(),
            run_id: run.id.clone(),
            initiated_by: run.created_by.clone(),
            base_revision: run.base_revision.clone(),
            fixture_digest: run.fixture_digest.clone(),
            digest: "a".repeat(64),
            elapsed_ms: 100,
            spend_cents: 0,
            candidates,
        };
        let compared = core
            .import_reality_measurements(&project, &run.id, "optional-gates", &batch)
            .await
            .unwrap();
        assert_eq!(compared.status, RealityRunStatus::Compared);
        assert!(
            compared
                .candidates
                .iter()
                .all(|candidate| candidate.status == RealityCandidateStatus::Passed)
        );
        assert!(
            compared
                .candidates
                .iter()
                .all(|candidate| candidate.offline_compatible.is_none()
                    && candidate.accessibility_passed.is_none())
        );
        assert_eq!(
            compared.winning_candidate_id,
            Some(run.candidates[0].id.clone())
        );
    }
}
