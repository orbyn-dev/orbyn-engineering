use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AssignRepairRequest, CounterexampleFinding, CounterexampleFixture,
    CounterexampleRun, CounterexampleSample, FindingDecision, FindingState, FindingVerdict,
    RunStatus, RunnerCapabilities, RunnerFixture, RunnerIdentity, RunnerRequest, RunnerResponse,
    ScenarioCache, ScenarioDecision, ScenarioDraft, ScenarioItem, ScenarioRevise, ScenarioRule,
    ScenarioRunStart, ScenarioSpec, ScenarioStep, ScheduleOutcome,
};
use tokio::sync::{Notify, watch};

use super::{RunnerFailure, ScenarioRunner, fixture_digest};
use crate::{Core, CoreConfig, crew::fixtures, error::CoreError, testing::TempDir};
fn open(data: &Path) -> Arc<Core> {
    let mut config = CoreConfig::new(data.to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    Arc::new(Core::open(config).unwrap())
}

fn spec() -> ScenarioSpec {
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

fn draft(title: &str) -> ScenarioDraft {
    ScenarioDraft {
        title: title.into(),
        spec: spec(),
        thread_id: None,
        message_id: None,
        decision_id: None,
    }
}

fn setup() -> (TempDir, Arc<Core>, String) {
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

fn create(core: &Arc<Core>, project: &str) -> orbyn_contracts::CounterexampleScenario {
    core.crew_counterexample_create(project, draft("Switching reviews keeps the detail"), true)
        .unwrap()
}

async fn wait_run(core: &Arc<Core>, project: &str, id: &str) -> CounterexampleRun {
    for _ in 0..4000 {
        let run = core.crew_counterexample_run(project, id).unwrap();
        if !matches!(run.status, RunStatus::Running | RunStatus::Proposed) {
            return run;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the Counterexamples run did not finish");
}

async fn wait_cancel(cancel: &mut watch::Receiver<bool>) {
    loop {
        if *cancel.borrow() {
            return;
        }
        if cancel.changed().await.is_err() {
            std::future::pending::<()>().await;
            return;
        }
    }
}

fn target_of(request: &RunnerRequest) -> String {
    request
        .schedule
        .steps
        .iter()
        .rev()
        .find_map(|step| match step {
            ScenarioStep::Select { item } => Some(item.clone()),
            _ => None,
        })
        .unwrap_or_else(|| request.items[0].key.clone())
}

fn final_sample(seq: u32, target: &str) -> CounterexampleSample {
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

fn samples(request: &RunnerRequest, mismatch: bool) -> Vec<CounterexampleSample> {
    let target = target_of(request);
    let first = request
        .items
        .iter()
        .map(|item| item.key.clone())
        .find(|key| key != &target)
        .unwrap_or_else(|| request.items[0].key.clone());
    let mut frames = vec![CounterexampleSample {
        seq: 0,
        t_ms: 0,
        phase: "loading".into(),
        selected: Some(first.clone()),
        detail: None,
        body: None,
        actions: Vec::new(),
        loading: true,
        completed: false,
        mutation_boundary: false,
    }];
    if mismatch {
        // The header moved to the selected item while the old body and action remained.
        frames.push(CounterexampleSample {
            seq: 1,
            t_ms: 16,
            phase: "switching".into(),
            selected: Some(target.clone()),
            detail: Some(target.clone()),
            body: Some(first.clone()),
            actions: vec![first.clone()],
            loading: false,
            completed: false,
            mutation_boundary: false,
        });
        frames.push(final_sample(2, &target));
    } else {
        frames.push(final_sample(1, &target));
    }
    frames
}

#[derive(Clone)]
enum Mode {
    Pass,
    Mismatch,
    Alternate,
    Error,
    /// A malformed runner observation: unknown item keys and raw prose where keys belong.
    RawText,
    Blocked {
        started: Arc<Notify>,
        release: Arc<Notify>,
    },
}

struct FakeRunner {
    mode: Mode,
    calls: Mutex<u32>,
    fixture_digest: String,
}

impl FakeRunner {
    fn new(mode: Mode) -> Arc<Self> {
        Self::with_digest(
            mode,
            fixture_digest(CounterexampleFixture::ReviewsSwitchIdentity),
        )
    }

    fn with_digest(mode: Mode, digest: &str) -> Arc<Self> {
        Arc::new(Self {
            mode,
            calls: Mutex::new(0),
            fixture_digest: digest.to_owned(),
        })
    }

    fn identity(&self) -> RunnerIdentity {
        RunnerIdentity {
            name: "fake-counterexample-runner".into(),
            version: "1".into(),
            digest: "fake-runner-digest".into(),
        }
    }

    fn caps(&self) -> RunnerCapabilities {
        RunnerCapabilities {
            name: "fake-counterexample-runner".into(),
            version: "1".into(),
            digest: "fake-runner-digest".into(),
            fixtures: vec![RunnerFixture {
                fixture: CounterexampleFixture::ReviewsSwitchIdentity,
                version: "1".into(),
                digest: self.fixture_digest.clone(),
            }],
            max_schedules: 8,
            budget_ms: 120_000,
            supports_variants: false,
        }
    }
}

#[async_trait]
impl ScenarioRunner for FakeRunner {
    async fn capabilities(&self) -> std::result::Result<RunnerCapabilities, RunnerFailure> {
        Ok(self.caps())
    }

    async fn run(
        &self,
        request: &RunnerRequest,
        _timeout: Duration,
        mut cancel: watch::Receiver<bool>,
    ) -> std::result::Result<RunnerResponse, RunnerFailure> {
        let call = {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            *calls
        };
        // A Blocked runner waits on its first call only, so one release lets the bounded plan run to
        // the end and the scenario-change check can decide staleness; later runs in the plan are fast.
        if call == 1
            && let Mode::Blocked { started, release } = &self.mode
        {
            started.notify_one();
            tokio::select! {
                _ = release.notified() => {}
                _ = wait_cancel(&mut cancel) => {
                    return Err(RunnerFailure { reason: "The run was cancelled.".into(), timed_out: false });
                }
            }
        }
        if matches!(self.mode, Mode::Error) {
            return Err(RunnerFailure {
                reason: "The fixture did not render.".into(),
                timed_out: false,
            });
        }
        let mismatch = match &self.mode {
            Mode::Pass | Mode::Blocked { .. } => false,
            Mode::Mismatch => true,
            Mode::Alternate => call % 2 == 1,
            Mode::Error => false,
            Mode::RawText => false,
        };
        let frames = match &self.mode {
            Mode::RawText => hostile_samples(),
            _ => samples(request, mismatch),
        };
        Ok(RunnerResponse {
            ok: true,
            runner: self.identity(),
            fixture: request.fixture,
            fixture_digest: self.fixture_digest.clone(),
            error: None,
            completed: true,
            samples: frames,
            duration_ms: 20,
            observed_tree: None,
        })
    }
}

/// What a buggy or modified runner might send: raw repository prose where only a scenario item
/// key is allowed. The core must reject it before judging or persisting anything.
fn hostile_samples() -> Vec<CounterexampleSample> {
    vec![CounterexampleSample {
        seq: 0,
        t_ms: 0,
        phase: "settled".into(),
        selected: Some("old".into()),
        detail: Some("old".into()),
        body: Some("raw repository prose that must never be stored".into()),
        actions: vec!["raw repository prose".into()],
        loading: false,
        completed: true,
        mutation_boundary: false,
    }]
}

fn start_body(
    scenario: &orbyn_contracts::CounterexampleScenario,
    thread: Option<&str>,
) -> ScenarioRunStart {
    ScenarioRunStart {
        digest: scenario.digest.clone(),
        thread_id: thread.map(str::to_owned),
    }
}

#[tokio::test]
async fn a_missing_or_mismatched_runner_can_never_start_a_run() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    // No runner is configured by default.
    let error = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::Invalid(_)), "{error:?}");
    // A runner declaring another fixture digest cannot observe this scenario.
    core.set_counterexample_runner_for_test(Some(FakeRunner::with_digest(
        Mode::Pass,
        "0000000000000000000000000000000000000000000000000000000000000000",
    )));
    let error = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::Invalid(_)), "{error:?}");
    // A stale digest is refused.
    let error = core
        .crew_counterexample_start(
            &project,
            &scenario.id,
            ScenarioRunStart {
                digest: "old".into(),
                thread_id: None,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(error, CoreError::Stale(_)), "{error:?}");
}

#[tokio::test]
async fn a_passing_exploration_records_repeatable_evidence_and_no_finding() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Pass)));
    let run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    assert_eq!(run.status, RunStatus::Running);
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Passed);
    let report = run.report.as_ref().expect("a report");
    assert_eq!(report.confidence, orbyn_contracts::Confidence::Repeatable);
    assert!(report.schedules_planned >= 2);
    assert_eq!(report.schedules_run, report.schedules_planned);
    assert!(
        report
            .results
            .iter()
            .all(|result| result.outcome == ScheduleOutcome::Pass)
    );
    assert!(report.reduced.is_none());
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .findings
            .is_empty()
    );
    // Rerunning the same scenario is allowed once the first run finished.
    let again = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &again.id).await.status,
        RunStatus::Passed
    );
}

#[tokio::test]
async fn a_transient_mismatch_becomes_a_repeatable_finding_and_an_inline_thread_event() {
    let (dir, core, project) = setup();
    let scenario = create(&core, &project);
    let thread = fixtures::thread(
        &core,
        fixtures::ThreadSeed::new(
            &project,
            "Chief reviews",
            "codex",
            &dir.path().to_string_lossy(),
        ),
    );
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Mismatch)));
    let run = core
        .crew_counterexample_start(
            &project,
            &scenario.id,
            start_body(&scenario, Some(&thread.id)),
        )
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.thread_id.as_deref(), Some(thread.id.as_str()));
    let report = run.report.as_ref().expect("a report");
    assert_eq!(report.confidence, orbyn_contracts::Confidence::Repeatable);
    let reduced = report.reduced.as_ref().expect("a reduced failure");
    assert_eq!(reduced.repeats, 3);
    assert_eq!(reduced.failures, 3);
    assert!(reduced.earliest.is_some());
    assert!(
        !reduced.timeline.is_empty(),
        "the replay timeline is recorded"
    );
    assert!(
        reduced
            .timeline
            .iter()
            .any(|frame| frame.detail.as_deref() == Some("new")
                && frame.body.as_deref() == Some("old")),
        "the timeline holds the observed mismatched frame"
    );
    assert!(
        report
            .results
            .iter()
            .any(|result| result.outcome == ScheduleOutcome::Fail)
    );

    let findings = core
        .crew_counterexample_project(&project)
        .await
        .unwrap()
        .findings;
    assert_eq!(findings.len(), 1);
    let finding = &findings[0];
    assert_eq!(finding.state, FindingState::Open);
    assert_eq!(finding.run_id, run.id);
    assert_eq!(finding.scenario_digest, scenario.digest);
    assert!(finding.summary.contains("#41"), "{}", finding.summary);
    assert!(finding.summary.contains("#42"), "{}", finding.summary);
    assert!(finding.digest.len() == 64);

    // The finding is a persisted event in the Chief thread with a fallback message.
    let events = core.store.events_after(&thread.id, 0, 50).unwrap();
    let custom = events.iter().find_map(|one| match &one.event {
        AgUiEvent::Custom { name, value } if name == "crew.counterexample_finding" => Some(value),
        _ => None,
    });
    let payload = custom.expect("a crew.counterexample_finding event");
    assert_eq!(payload["findingId"], finding.id);
    assert_eq!(payload["runId"], run.id);
    assert_eq!(payload["confidence"], "repeatable");
    assert!(events.iter().any(|one| matches!(&one.event, AgUiEvent::TextMessageContent { delta, .. } if delta.contains("Counterexample"))));

    // A second start while nothing is live is allowed; the first run is finished. This pass
    // predates the repair assignment, so it must not be usable to verify the repair.
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Pass)));
    let early_pass = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let early_pass = wait_run(&core, &project, &early_pass.id).await;
    assert_eq!(early_pass.status, RunStatus::Passed);

    // One repair owner and a different independent verifier.
    assert!(matches!(
        core.crew_counterexample_assign_repair(
            &project,
            &finding.id,
            AssignRepairRequest {
                owner_bot_id: "builder".into(),
                verifier_bot_id: Some("builder".into()),
                note: None,
            },
        ),
        Err(CoreError::Invalid(_))
    ));
    let assigned = core
        .crew_counterexample_assign_repair(
            &project,
            &finding.id,
            AssignRepairRequest {
                owner_bot_id: "builder".into(),
                verifier_bot_id: Some("reviewer".into()),
                note: Some("Fix the late reply.".into()),
            },
        )
        .unwrap();
    assert_eq!(assigned.state, FindingState::Assigned);
    assert_eq!(
        assigned.assignment.as_ref().unwrap().owner_bot_id,
        "builder"
    );
    assert_eq!(
        assigned
            .assignment
            .as_ref()
            .unwrap()
            .verifier_bot_id
            .as_deref(),
        Some("reviewer")
    );

    // A single active owner cannot be replaced before the bounded checks escalate.
    assert!(matches!(
        core.crew_counterexample_assign_repair(
            &project,
            &finding.id,
            AssignRepairRequest {
                owner_bot_id: "other-builder".into(),
                verifier_bot_id: Some("reviewer".into()),
                note: None,
            },
        ),
        Err(CoreError::Invalid(_))
    ));
    // A passing run from before the assignment cannot verify the repair.
    let early = core
        .crew_counterexample_verify_finding(
            &project,
            &finding.id,
            FindingVerdict {
                digest: finding.digest.clone(),
                passed: true,
                run_id: Some(early_pass.id.clone()),
                variation_run_id: None,
                note: None,
            },
        )
        .unwrap_err();
    assert!(matches!(early, CoreError::Invalid(_)), "{early:?}");
    // A fresh passing run after the assignment is the verifier's evidence.
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Pass)));
    let passing = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let passing = wait_run(&core, &project, &passing.id).await;
    assert_eq!(passing.status, RunStatus::Passed);

    // Passing verification requires a passing run of the same scenario version.
    let no_run = core
        .crew_counterexample_verify_finding(
            &project,
            &finding.id,
            FindingVerdict {
                digest: finding.digest.clone(),
                passed: true,
                run_id: None,
                variation_run_id: None,
                note: None,
            },
        )
        .unwrap_err();
    assert!(matches!(no_run, CoreError::Invalid(_)), "{no_run:?}");
    let verified = core
        .crew_counterexample_verify_finding(
            &project,
            &finding.id,
            FindingVerdict {
                digest: finding.digest.clone(),
                passed: true,
                run_id: Some(passing.id.clone()),
                variation_run_id: None,
                note: None,
            },
        )
        .unwrap();
    assert_eq!(verified.state, FindingState::Verified);
    // A verified finding stays on record.
    assert!(matches!(
        core.crew_counterexample_dismiss_finding(
            &project,
            &finding.id,
            FindingDecision {
                digest: finding.digest.clone(),
                reason: None,
            },
        ),
        Err(CoreError::Invalid(_))
    ));
}

mod hardening;
mod lifecycle;
