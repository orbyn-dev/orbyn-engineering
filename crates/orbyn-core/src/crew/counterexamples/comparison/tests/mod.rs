use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    ComparisonCandidate, ComparisonClassification, ComparisonDecisionOutcome, ComparisonStart,
    ComparisonState, ComparisonVariant, ComparisonVersionStatus, CounterexampleComparisonView,
    CounterexampleFixture, CounterexampleSample, CounterexampleScenario, RunnerBuildStamp,
    RunnerCapabilities, RunnerFixture, RunnerIdentity, RunnerRequest, RunnerResponse, RunnerTree,
    ScenarioCache, ScenarioDraft, ScenarioItem, ScenarioRule, ScenarioSpec, ScenarioStep,
    ScheduleOutcome, ViolationKind,
};
use tokio::sync::watch;

use super::super::{RunnerFailure, ScenarioRunner, fixture_digest};
use crate::{Core, CoreConfig, crew::fixtures, error::CoreError, testing::TempDir};

mod binding;
mod decisions;
mod double;
mod reality;
mod reality_e2e;
mod reality_edges;
use double::*;
mod hardening;
mod safety;
mod variants;

pub(super) fn open(data: &Path) -> Arc<Core> {
    let mut config = CoreConfig::new(data.to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    Arc::new(Core::open(config).unwrap())
}

pub(super) fn spec() -> ScenarioSpec {
    ScenarioSpec {
        fixture: CounterexampleFixture::ReviewsSwitchIdentity,
        items: vec![
            ScenarioItem {
                key: "old".into(),
                label: "#41".into(),
                title: "First layer".into(),
            },
            ScenarioItem {
                key: "new".into(),
                label: "#42".into(),
                title: "Second layer".into(),
            },
        ],
        rule: ScenarioRule::Identity,
        steps: vec![
            ScenarioStep::Open,
            ScenarioStep::Select { item: "old".into() },
            ScenarioStep::Select { item: "new".into() },
        ],
        cache: ScenarioCache::Cold,
    }
}

pub(super) fn draft(title: &str) -> ScenarioDraft {
    ScenarioDraft {
        title: title.into(),
        spec: spec(),
        thread_id: None,
        message_id: None,
        decision_id: None,
    }
}

pub(super) fn setup() -> (TempDir, Arc<Core>, String) {
    let dir = TempDir::new();
    let core = open(dir.path());
    let project = fixtures::project(
        &core,
        &dir.path().to_string_lossy(),
        "Counterexamples",
        false,
    );
    core.store.trust_project(&project.id, "test").unwrap();
    (dir, core, project.id)
}

pub(super) fn create(core: &Arc<Core>, project: &str) -> CounterexampleScenario {
    core.crew_counterexample_create(project, draft("Switching reviews keeps the detail"), true)
        .unwrap()
}

pub(super) fn thread(core: &Arc<Core>, dir: &TempDir, project: &str) -> orbyn_contracts::Thread {
    fixtures::thread(
        core,
        fixtures::ThreadSeed::new(
            project,
            "Chief reviews",
            "codex",
            &dir.path().to_string_lossy(),
        ),
    )
}

/// Full object-id-shaped fake commits for the variant test double. Real runs use git commits;
/// the core validates that observed commits and trees are 40- or 64-hex object ids.
pub(super) const BASE_COMMIT: &str = "1111111111111111111111111111111111111111";
pub(super) const A_COMMIT: &str = "2222222222222222222222222222222222222222";
pub(super) const B_COMMIT: &str = "3333333333333333333333333333333333333333";
pub(super) const COMBINED_COMMIT: &str = "4444444444444444444444444444444444444444";
pub(super) const UNEXPECTED_COMMIT: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

pub(super) fn candidate(id: &str, label: &str, path: &str) -> ComparisonCandidate {
    ComparisonCandidate {
        id: id.into(),
        label: label.into(),
        paths: vec![path.into()],
        behaviors: vec!["reviews.identity".into()],
        // The variant double reports fixed commits per slot; candidates default to them so
        // ordinary comparisons bind their observed trees. Tests can override a revision.
        revision: Some(
            match id {
                "bot-a" | "bot-0" => A_COMMIT,
                "bot-b" | "bot-1" => B_COMMIT,
                other => {
                    return ComparisonCandidate {
                        id: id.into(),
                        label: label.into(),
                        paths: vec![path.into()],
                        behaviors: vec!["reviews.identity".into()],
                        revision: Some(format!("{other}-unused")),
                    };
                }
            }
            .into(),
        ),
    }
}

pub(super) fn candidates() -> Vec<ComparisonCandidate> {
    vec![
        candidate(
            "bot-a",
            "Blank while loading",
            "web/src/features/reviews/List.tsx",
        ),
        candidate(
            "bot-b",
            "Keep #41, labelled",
            "web/src/features/reviews/Detail.tsx",
        ),
    ]
}

pub(super) fn start_body(scenario: &CounterexampleScenario) -> ComparisonStart {
    ComparisonStart {
        scenario_id: scenario.id.clone(),
        digest: scenario.digest.clone(),
        candidates: candidates(),
        schedule_id: None,
        question: None,
        finding_id: None,
        thread_id: None,
    }
}

pub(super) async fn wait_comparison(
    core: &Arc<Core>,
    project: &str,
    id: &str,
) -> CounterexampleComparisonView {
    for _ in 0..4000 {
        let view = core
            .crew_counterexample_comparison(project, id)
            .await
            .unwrap();
        if view.comparison.state != ComparisonState::Running {
            return view;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the Counterexamples comparison did not finish");
}

pub(super) async fn wait_run(
    core: &Arc<Core>,
    project: &str,
    id: &str,
) -> orbyn_contracts::CounterexampleRun {
    for _ in 0..4000 {
        let run = core.crew_counterexample_run(project, id).unwrap();
        if !matches!(
            run.status,
            orbyn_contracts::RunStatus::Running | orbyn_contracts::RunStatus::Proposed
        ) {
            return run;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the Counterexamples run did not finish");
}

pub(super) fn initial(first: &str) -> CounterexampleSample {
    CounterexampleSample {
        seq: 0,
        t_ms: 0,
        phase: "idle".into(),
        selected: Some(first.into()),
        detail: Some(first.into()),
        body: Some(first.into()),
        actions: vec![first.into()],
        loading: false,
        completed: false,
        mutation_boundary: false,
    }
}

pub(super) fn blank(target: &str, seq: u32) -> CounterexampleSample {
    CounterexampleSample {
        seq,
        t_ms: u64::from(seq) * 16,
        phase: "switching".into(),
        selected: Some(target.into()),
        detail: None,
        body: None,
        actions: Vec::new(),
        loading: true,
        completed: false,
        mutation_boundary: false,
    }
}

pub(super) fn labelled(target: &str, shown: &str, seq: u32) -> CounterexampleSample {
    CounterexampleSample {
        seq,
        t_ms: u64::from(seq) * 16,
        phase: "switching".into(),
        selected: Some(target.into()),
        detail: Some(shown.into()),
        body: Some(shown.into()),
        actions: Vec::new(),
        loading: true,
        completed: false,
        mutation_boundary: false,
    }
}

pub(super) fn mismatch(target: &str, previous: &str, seq: u32) -> CounterexampleSample {
    CounterexampleSample {
        seq,
        t_ms: u64::from(seq) * 16,
        phase: "switching".into(),
        selected: Some(target.into()),
        detail: Some(target.into()),
        body: Some(previous.into()),
        actions: vec![previous.into()],
        loading: false,
        completed: false,
        mutation_boundary: false,
    }
}

pub(super) fn settled(target: &str, seq: u32) -> CounterexampleSample {
    CounterexampleSample {
        seq,
        t_ms: u64::from(seq) * 16,
        phase: "settled".into(),
        selected: Some(target.into()),
        detail: Some(target.into()),
        body: Some(target.into()),
        actions: vec![target.into()],
        loading: false,
        completed: true,
        mutation_boundary: false,
    }
}
