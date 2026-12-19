//! P6 cost ceiling: the hand-authored fixtures plan at most two schedules within 30 seconds.

use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    CounterexampleFixture, CounterexampleSample, RunStatus, RunnerCapabilities, RunnerFixture,
    RunnerIdentity, RunnerRequest, RunnerResponse, ScenarioCache, ScenarioDraft, ScenarioItem,
    ScenarioRule, ScenarioRunStart, ScenarioSpec, ScenarioStep,
};
use tokio::sync::watch;

use super::test_support::plain_core;
use super::{RunnerFailure, ScenarioRunner, fixture_digest};
use crate::testing::TempDir;

struct PassRunner;

#[async_trait]
impl ScenarioRunner for PassRunner {
    async fn capabilities(&self) -> Result<RunnerCapabilities, RunnerFailure> {
        Ok(RunnerCapabilities {
            name: "p6-runner".into(),
            version: "1".into(),
            digest: "p6-digest".into(),
            fixtures: [
                CounterexampleFixture::InboxDraftPreservation,
                CounterexampleFixture::ChiefModelInheritance,
            ]
            .into_iter()
            .map(|fixture| RunnerFixture {
                fixture,
                version: "1".into(),
                digest: fixture_digest(fixture).into(),
            })
            .collect(),
            max_schedules: 8,
            budget_ms: 120_000,
            supports_variants: false,
        })
    }

    async fn run(
        &self,
        request: &RunnerRequest,
        _timeout: Duration,
        _cancel: watch::Receiver<bool>,
    ) -> Result<RunnerResponse, RunnerFailure> {
        let target = request
            .schedule
            .steps
            .iter()
            .rev()
            .find_map(|step| match step {
                ScenarioStep::Select { item } => Some(item.clone()),
                _ => None,
            })
            .unwrap_or_else(|| request.items[0].key.clone());
        Ok(RunnerResponse {
            ok: true,
            runner: RunnerIdentity {
                name: "p6-runner".into(),
                version: "1".into(),
                digest: "p6-digest".into(),
            },
            fixture: request.fixture,
            fixture_digest: fixture_digest(request.fixture).into(),
            error: None,
            completed: true,
            samples: vec![CounterexampleSample {
                seq: 0,
                t_ms: 0,
                phase: "settled".into(),
                selected: Some(target.clone()),
                detail: Some(target.clone()),
                body: Some(target),
                actions: Vec::new(),
                loading: false,
                completed: true,
                mutation_boundary: false,
            }],
            duration_ms: 5,
            observed_tree: None,
        })
    }
}

fn p6_draft(fixture: CounterexampleFixture, rule: ScenarioRule) -> ScenarioDraft {
    ScenarioDraft {
        title: "P6 bounded fixture".into(),
        spec: ScenarioSpec {
            fixture,
            items: vec![
                ScenarioItem {
                    key: "old".into(),
                    label: "Sonnet 4.6".into(),
                    title: "Medium".into(),
                },
                ScenarioItem {
                    key: "new".into(),
                    label: "Opus 4.6".into(),
                    title: "High".into(),
                },
            ],
            rule,
            steps: vec![
                ScenarioStep::Open,
                ScenarioStep::Select { item: "new".into() },
                ScenarioStep::WaitFor { item: "new".into() },
            ],
            cache: ScenarioCache::Cold,
        },
        thread_id: None,
        message_id: None,
        decision_id: None,
    }
}

#[tokio::test]
async fn p6_fixture_runs_are_bounded_to_two_schedules_and_thirty_seconds() {
    let dir = TempDir::new();
    let core = plain_core(&dir);
    let path = dir.path().join("project-p6");
    std::fs::create_dir_all(&path).unwrap();
    let project = crate::crew::fixtures::project(&core, &path.to_string_lossy(), "p6", false);
    core.store.trust_project(&project.id, "test").unwrap();
    core.set_counterexample_runner_for_test(Some(std::sync::Arc::new(PassRunner)));
    for (fixture, rule) in [
        (
            CounterexampleFixture::InboxDraftPreservation,
            ScenarioRule::Preservation,
        ),
        (
            CounterexampleFixture::ChiefModelInheritance,
            ScenarioRule::Inheritance,
        ),
    ] {
        let scenario = core
            .crew_counterexample_create(&project.id, p6_draft(fixture, rule), true)
            .unwrap();
        let started = core
            .crew_counterexample_start(
                &project.id,
                &scenario.id,
                ScenarioRunStart {
                    digest: scenario.digest.clone(),
                    thread_id: None,
                },
            )
            .await
            .unwrap();
        let mut run = core
            .crew_counterexample_run(&project.id, &started.id)
            .unwrap();
        for _ in 0..40_000 {
            run = core
                .crew_counterexample_run(&project.id, &started.id)
                .unwrap();
            if !matches!(run.status, RunStatus::Running | RunStatus::Proposed) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(run.status, RunStatus::Passed, "{:?}", run.error);
        let report = run.report.unwrap();
        assert!(
            report.schedules_planned <= 2,
            "{}",
            report.schedules_planned
        );
        assert!(report.budget_ms <= 30_000, "{}", report.budget_ms);
        assert_eq!(report.schedules_run, report.schedules_planned);
    }
    let wrong = core.crew_counterexample_create(
        &project.id,
        p6_draft(
            CounterexampleFixture::InboxDraftPreservation,
            ScenarioRule::Inheritance,
        ),
        true,
    );
    assert!(wrong.is_err());
    core.runs.shutdown().await;
}
