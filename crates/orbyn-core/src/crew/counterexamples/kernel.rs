//! Compiled Kernel integration seam for Counterexample finding proposal
//! (`crew.counterexample.propose.v1`). Pure proposer only: zero DB writes, zero verify authority.

use orbyn_contracts::{
    CounterexampleFinding, CounterexampleRun, CounterexampleRunReport, CounterexampleScenario,
};

use super::finding::finding_from_run;
use crate::app::Core;
use crate::plugins::kernel::IntegrationDescriptor;

pub(crate) const COUNTEREXAMPLE_PROPOSE_KEY: &str = "crew.counterexample.propose.v1";

pub(crate) const INTEGRATION: IntegrationDescriptor = IntegrationDescriptor {
    id: "orbyn.crew.counterexample-proposer",
    key: COUNTEREXAMPLE_PROPOSE_KEY,
    domain: "crew",
};

fn propose_finding_plugin(
    scenario: &CounterexampleScenario,
    run: &CounterexampleRun,
    report: &CounterexampleRunReport,
) -> Option<CounterexampleFinding> {
    finding_from_run(scenario, run, report)
}

impl Core {
    /// Proposes a counterexample finding for a finished run without writing to storage.
    pub fn propose_counterexample_finding(
        &self,
        scenario: &CounterexampleScenario,
        run: &CounterexampleRun,
        report: &CounterexampleRunReport,
    ) -> Option<CounterexampleFinding> {
        if self.kernel_integration_selected(COUNTEREXAMPLE_PROPOSE_KEY) {
            propose_finding_plugin(scenario, run, report)
        } else {
            finding_from_run(scenario, run, report)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use orbyn_contracts::{
        AssignRepairRequest, Confidence, CounterexampleSample, FindingState, FindingVerdict,
        ReducedFailure, RunStatus, ScenarioCache, ScenarioStep, ViolationKind,
    };

    use super::*;
    use crate::app::CoreConfig;
    use crate::crew::counterexamples::test_support::{scenario_draft, trusted_project};
    use crate::error::CoreError;
    use crate::testing::TempDir;

    fn core_with(keys: Vec<String>) -> (TempDir, Arc<Core>, String) {
        let dir = TempDir::new();
        let mut cfg = CoreConfig::new(dir.path().to_owned(), "http://127.0.0.1:1".into());
        cfg.crew_preview = true;
        cfg.crew_confine_workers = false;
        cfg.kernel_integrations = keys;
        let core = Arc::new(Core::open(cfg).unwrap());
        let (project, _) = trusted_project(&core, &dir, "ce-kernel");
        (dir, core, project)
    }

    fn report(confidence: Confidence) -> CounterexampleRunReport {
        let earliest = CounterexampleSample {
            seq: 2,
            t_ms: 40,
            phase: "settled".into(),
            selected: Some("new".into()),
            detail: Some("new".into()),
            body: Some("old".into()),
            actions: vec![],
            loading: false,
            completed: true,
            mutation_boundary: false,
        };
        CounterexampleRunReport {
            schedules_planned: 2,
            schedules_run: 2,
            results: vec![],
            confidence,
            budget_ms: 5_000,
            elapsed_ms: 250,
            reduced: Some(ReducedFailure {
                steps: vec![
                    ScenarioStep::Open,
                    ScenarioStep::Select { item: "new".into() },
                ],
                reply_order: vec!["new".into(), "old".into()],
                cache: ScenarioCache::Cold,
                repeats: 3,
                failures: 3,
                earliest: Some(earliest.clone()),
                violation: Some(ViolationKind::BodyMismatch),
                timeline: vec![earliest],
            }),
        }
    }

    fn make_run(
        s: &CounterexampleScenario,
        id: &str,
        status: RunStatus,
        report: Option<CounterexampleRunReport>,
        finished_at: &str,
    ) -> CounterexampleRun {
        CounterexampleRun {
            id: id.into(),
            project_id: s.project_id.clone(),
            scenario_id: s.id.clone(),
            scenario_version: s.version,
            digest: s.digest.clone(),
            fixture: s.spec.fixture,
            fixture_digest: s.fixture_digest.clone(),
            revision: "rev-h7".into(),
            status,
            report,
            runner: None,
            error: None,
            thread_id: None,
            started_at: Some("2026-01-01T00:00:00Z".into()),
            finished_at: Some(finished_at.into()),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: finished_at.into(),
        }
    }

    #[tokio::test]
    async fn parity_verifier_authority_and_instant_rollback() {
        let (_d1, legacy, p1) = core_with(vec![]);
        let (_d2, core, project) = core_with(vec![COUNTEREXAMPLE_PROPOSE_KEY.to_owned()]);
        assert!(!legacy.kernel_integration_selected(COUNTEREXAMPLE_PROPOSE_KEY));
        assert!(core.kernel_integration_selected(COUNTEREXAMPLE_PROPOSE_KEY));

        let draft = scenario_draft("Switch identity", None, None);
        let s = core
            .crew_counterexample_create(&project, draft, true)
            .unwrap();
        let rep = report(Confidence::Repeatable);
        let t0 = "2026-01-01T00:01:00Z";
        let fail = make_run(&s, "run-fail", RunStatus::Failed, Some(rep.clone()), t0);
        let propose =
            |c: &Core, r: &CounterexampleRunReport| c.propose_counterexample_finding(&s, &fail, r);
        let leg = propose(&legacy, &rep).unwrap();
        let proposed = propose(&core, &rep).unwrap();
        assert_eq!(leg.digest, proposed.digest);
        assert_eq!(leg.summary, proposed.summary);
        assert_eq!(leg.violation, proposed.violation);
        assert_eq!(leg.confidence, proposed.confidence);
        assert_eq!(leg.state, proposed.state);
        assert!(propose(&core, &report(Confidence::Unstable)).is_none());
        let no_rows = |c: &Core, p: &str| c.store.counterexample_findings(p).unwrap().is_empty();
        assert!(no_rows(&core, &project) && no_rows(&legacy, &p1));
        core.store.counterexample_insert_run(&fail).unwrap();
        core.store.counterexample_insert_finding(&proposed).unwrap();
        let assign = |o: &str, v: &str| {
            let req = AssignRepairRequest {
                owner_bot_id: o.into(),
                verifier_bot_id: Some(v.into()),
                note: None,
            };
            core.crew_counterexample_assign_repair(&project, &proposed.id, req)
        };
        let same = assign("bot-a", "bot-a");
        assert!(matches!(same, Err(CoreError::Invalid(_))));
        let get = || {
            core.crew_counterexample_finding(&project, &proposed.id)
                .unwrap()
        };
        assert_eq!(get().state, FindingState::Open);
        let assigned = assign("bot-owner", "bot-verifier").unwrap();
        assert_eq!(assigned.state, FindingState::Assigned);
        let verify = |digest: String, run_id: &str| {
            let v = FindingVerdict {
                digest,
                passed: true,
                run_id: Some(run_id.into()),
                variation_run_id: None,
                note: None,
            };
            core.crew_counterexample_verify_finding(&project, &proposed.id, v)
        };
        let bad_dig = verify("0".repeat(64), &fail.id);
        assert!(matches!(bad_dig, Err(CoreError::Stale(_))));
        let bad_run = verify(proposed.digest.clone(), &fail.id);
        assert!(matches!(bad_run, Err(CoreError::Invalid(_))));
        assert_eq!(get().state, FindingState::Assigned);
        assert_eq!(get().attempts, 0);
        let pass = make_run(
            &s,
            "run-pass",
            RunStatus::Passed,
            None,
            "2099-01-01T00:00:00Z",
        );
        core.store.counterexample_insert_run(&pass).unwrap();
        let verified = verify(proposed.digest.clone(), &pass.id).unwrap();
        assert_eq!(verified.state, FindingState::Verified);
        let reg = core.integration_registry();
        reg.force_legacy(COUNTEREXAMPLE_PROPOSE_KEY);
        assert!(!core.kernel_integration_selected(COUNTEREXAMPLE_PROPOSE_KEY));
        let rolled = propose(&core, &rep).unwrap();
        assert_eq!(rolled.digest, proposed.digest);
        assert_eq!(rolled.summary, proposed.summary);
        core.shutdown().await;
        assert!(core.integration_registry().is_shutdown());
    }
}
