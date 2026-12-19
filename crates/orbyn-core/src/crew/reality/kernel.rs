//! Compiled Kernel integration seam for Parallel Reality deterministic comparison
//! (`crew.reality.compare.v1`). Pure comparator only: zero DB writes, zero merge/accept authority.

use orbyn_contracts::CrewRealityRun;

use crate::app::Core;
use crate::plugins::kernel::IntegrationDescriptor;
use crate::store::crew_reality::evaluate::{self, ComparisonOutcome};

pub(crate) const REALITY_COMPARE_KEY: &str = "crew.reality.compare.v1";

pub(crate) const INTEGRATION: IntegrationDescriptor = IntegrationDescriptor {
    id: "orbyn.crew.reality-compare",
    key: REALITY_COMPARE_KEY,
    domain: "crew",
};

fn compare_candidates_plugin(run: &CrewRealityRun) -> ComparisonOutcome {
    evaluate::compare_candidates(run)
}

impl Core {
    /// Compares frozen candidate metrics without writing to storage or accepting/merging a branch.
    pub fn compare_reality_candidates(&self, run: &CrewRealityRun) -> ComparisonOutcome {
        if self.kernel_integration_selected(REALITY_COMPARE_KEY) {
            compare_candidates_plugin(run)
        } else {
            evaluate::compare_candidates(run)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use orbyn_contracts::{RealityCandidateStatus, RealityEvaluationCriteria, RealityRunStatus};

    use super::*;
    use crate::app::CoreConfig;
    use crate::crew::fixtures;
    use crate::crew::reality::measured::{CandidateMeasurement, IndependentGates, Measurements};
    use crate::crew::reality::tests::sample_run_request;
    use crate::testing::{TempDir, git, run_git};

    fn core_with(keys: Vec<String>) -> (TempDir, Core, String) {
        let dir = TempDir::new();
        let mut cfg = CoreConfig::new(dir.path().to_owned(), "http://127.0.0.1:1".into());
        cfg.crew_preview = true;
        cfg.crew_confine_workers = false;
        cfg.kernel_integrations = keys;
        let core = Core::open(cfg).unwrap();
        let p = fixtures::project(&core, &dir.path().to_string_lossy(), "RealityKernel", false);
        core.store.trust_project(&p.id, "tester").unwrap();
        (dir, core, p.id)
    }

    fn set_metrics(run: &mut CrewRealityRun, pairs: [(u32, u32); 2]) {
        for (c, (lat, mem)) in run.candidates.iter_mut().zip(pairs) {
            c.status = RealityCandidateStatus::Passed;
            c.functional_passed = true;
            c.existing_tests_passed = true;
            c.migration_compatible = true;
            c.offline_compatible = Some(true);
            c.accessibility_passed = Some(true);
            c.security_passed = true;
            c.latency_p95_ms = Some(lat);
            c.memory_peak_mb = Some(mem);
        }
    }

    #[tokio::test]
    async fn parity_verifier_authority_and_instant_rollback() {
        let (_d1, legacy, p1) = core_with(vec![]);
        let (dir, core, project) = core_with(vec![REALITY_COMPARE_KEY.to_owned()]);
        assert!(!legacy.kernel_integration_selected(REALITY_COMPARE_KEY));
        assert!(core.kernel_integration_selected(REALITY_COMPARE_KEY));

        let base = legacy
            .create_reality_run(&p1, sample_run_request(Default::default()), "person")
            .unwrap();
        let (mut dom, mut tie, mut bnd) = (base.clone(), base.clone(), base);
        set_metrics(&mut dom, [(40, 100), (60, 140)]);
        let o_dom = core.compare_reality_candidates(&dom);
        assert_eq!(legacy.compare_reality_candidates(&dom), o_dom);
        let c0 = Some(dom.candidates[0].id.clone());
        assert_eq!(o_dom.winning_candidate_id, c0);
        assert!(o_dom.trade_off_summary.contains("latency_p95_ms delta"));
        set_metrics(&mut tie, [(40, 140), (60, 100)]);
        let o_tie = core.compare_reality_candidates(&tie);
        assert_eq!(legacy.compare_reality_candidates(&tie), o_tie);
        assert_eq!(o_tie.status, RealityRunStatus::Compared);
        assert_eq!(o_tie.winning_candidate_id, None);
        bnd.criteria = RealityEvaluationCriteria {
            max_latency_p95_ms: Some(50),
            max_memory_peak_mb: Some(110),
            ..Default::default()
        };
        set_metrics(&mut bnd, [(55, 100), (45, 120)]);
        let o_bnd = core.compare_reality_candidates(&bnd);
        assert_eq!(legacy.compare_reality_candidates(&bnd), o_bnd);
        assert_eq!(o_bnd.status, RealityRunStatus::NoWinner);
        assert!(core.list_reality_runs(&project).unwrap().is_empty());

        let root = dir.path();
        let rev = |r: &str| {
            String::from_utf8(git(root, &["rev-parse", r]).stdout)
                .unwrap()
                .trim()
                .to_owned()
        };
        for args in [
            &["init", "-b", "main"][..],
            &["config", "user.name", "Reality kernel"],
            &["config", "user.email", "test@example.invalid"],
            &["commit", "--allow-empty", "-m", "base"],
        ] {
            run_git(root, args);
        }
        let mut req = sample_run_request(Default::default());
        req.base_revision = rev("HEAD");
        req.fixture_digest = "f".repeat(64);
        for spec in &req.candidates {
            run_git(root, &["checkout", "-b", &spec.worktree_branch, "main"]);
            std::fs::write(root.join("fixture"), &spec.label).unwrap();
            run_git(root, &["add", "fixture"]);
            run_git(root, &["commit", "-m", "candidate"]);
        }
        run_git(root, &["checkout", "main"]);
        let run = core.create_reality_run(&project, req, "person").unwrap();
        let proposed = core.compare_reality_candidates(&run);
        assert_eq!(proposed.status, RealityRunStatus::Inconclusive);

        let mut batch = Measurements {
            project: project.clone(),
            comparison: "cmp-h7".into(),
            run_id: run.id.clone(),
            initiated_by: run.created_by.clone(),
            base_revision: run.base_revision.clone(),
            fixture_digest: run.fixture_digest.clone(),
            digest: "a".repeat(64),
            elapsed_ms: 100,
            spend_cents: 0,
            candidates: run
                .candidates
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    let commit = rev(&row.worktree_branch);
                    let tree = rev(&format!("{commit}^{{tree}}"));
                    CandidateMeasurement {
                        candidate_id: row.id.clone(),
                        isolated_workspace_id: format!("ws-{i}"),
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
                            tests: i == 1,
                            migration: true,
                            security: true,
                            offline: None,
                            accessibility: None,
                            latency_p95_ms: None,
                            memory_peak_mb: None,
                            metrics: BTreeMap::new(),
                        },
                    }
                })
                .collect(),
        };

        let mut bad = batch.clone();
        bad.candidates[0].gates.digest = "bad-digest".into();
        let e1 = core.import_reality_measurements(&project, &run.id, "cmp-h7", &bad);
        assert!(e1.await.is_err());
        batch.spend_cents = run.spend_budget_cents + 1;
        let e2 = core.import_reality_measurements(&project, &run.id, "cmp-h7", &batch);
        assert!(e2.await.is_err());
        let rows = core.list_reality_runs(&project).unwrap();
        assert_eq!(rows[0].status, RealityRunStatus::Proposed);
        batch.spend_cents = 10;
        let ok = core
            .import_reality_measurements(&project, &run.id, "cmp-h7", &batch)
            .await
            .unwrap();
        let c1 = Some(run.candidates[1].id.clone());
        assert_eq!(ok.winning_candidate_id, c1);
        let reg = core.integration_registry();
        reg.force_legacy(REALITY_COMPARE_KEY);
        assert!(!core.kernel_integration_selected(REALITY_COMPARE_KEY));
        let rolled = core.compare_reality_candidates(&ok);
        assert_eq!(rolled, evaluate::compare_candidates(&ok));
        core.shutdown().await;
        assert!(core.integration_registry().is_shutdown());
    }
}
