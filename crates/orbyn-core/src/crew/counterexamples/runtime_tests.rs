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
    ReverseOnly,
    Error,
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
        if let Mode::Blocked { started, release } = &self.mode {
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
        let target = target_of(request);
        let target_first = request
            .schedule
            .replies
            .first()
            .is_some_and(|reply| reply.item == target)
            && request.schedule.replies.len() > 1;
        let mismatch = match &self.mode {
            Mode::Pass | Mode::Blocked { .. } => false,
            Mode::Mismatch => true,
            Mode::Alternate => call % 2 == 1,
            Mode::ReverseOnly => target_first,
            Mode::Error => false,
        };
        Ok(RunnerResponse {
            ok: true,
            runner: self.identity(),
            fixture: request.fixture,
            fixture_digest: self.fixture_digest.clone(),
            error: None,
            completed: true,
            samples: samples(request, mismatch),
            duration_ms: 20,
        })
    }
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

    // A second start while nothing is live is allowed; the first run is finished.
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Pass)));
    let passing = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let passing = wait_run(&core, &project, &passing.id).await;
    assert_eq!(passing.status, RunStatus::Passed);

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

    // Passing verification requires a passing run of the same scenario version.
    let no_run = core
        .crew_counterexample_verify_finding(
            &project,
            &finding.id,
            FindingVerdict {
                digest: finding.digest.clone(),
                passed: true,
                run_id: None,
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

#[tokio::test]
async fn failed_repairs_escalate_after_the_limit_and_a_person_can_reauthorize_or_dismiss() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Mismatch)));
    let run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Failed);
    let finding: CounterexampleFinding = core
        .crew_counterexample_project(&project)
        .await
        .unwrap()
        .findings
        .remove(0);
    let assigned = core
        .crew_counterexample_assign_repair(
            &project,
            &finding.id,
            AssignRepairRequest {
                owner_bot_id: "builder".into(),
                verifier_bot_id: Some("reviewer".into()),
                note: None,
            },
        )
        .unwrap();
    let failed_once = core
        .crew_counterexample_verify_finding(
            &project,
            &finding.id,
            FindingVerdict {
                digest: assigned.digest.clone(),
                passed: false,
                run_id: None,
                note: Some("Still fails the unchanged case.".into()),
            },
        )
        .unwrap();
    assert_eq!(failed_once.attempts, 1);
    assert_eq!(failed_once.state, FindingState::Assigned);
    let failed_twice = core
        .crew_counterexample_verify_finding(
            &project,
            &finding.id,
            FindingVerdict {
                digest: assigned.digest.clone(),
                passed: false,
                run_id: None,
                note: Some("Still fails after the second repair.".into()),
            },
        )
        .unwrap();
    assert_eq!(failed_twice.attempts, 2);
    assert_eq!(failed_twice.state, FindingState::Escalated);
    // A stale digest is refused; the person can re-authorize one more bounded cycle.
    assert!(matches!(
        core.crew_counterexample_assign_repair(
            &project,
            &finding.id,
            AssignRepairRequest {
                owner_bot_id: "builder".into(),
                verifier_bot_id: Some("reviewer".into()),
                note: None,
            },
        ),
        Ok(_)
    ));
    let reactivated = core
        .crew_counterexample_finding(&project, &finding.id)
        .unwrap();
    assert_eq!(reactivated.state, FindingState::Assigned);
    assert_eq!(reactivated.attempts, 0);
    // Dismissal needs the current digest and records no policy.
    assert!(matches!(
        core.crew_counterexample_dismiss_finding(
            &project,
            &finding.id,
            FindingDecision {
                digest: "old".into(),
                reason: None,
            },
        ),
        Err(CoreError::Stale(_))
    ));
    let dismissed = core
        .crew_counterexample_dismiss_finding(
            &project,
            &finding.id,
            FindingDecision {
                digest: reactivated.digest.clone(),
                reason: Some("Two repairs did not resolve it; stop asking.".into()),
            },
        )
        .unwrap();
    assert_eq!(dismissed.state, FindingState::Dismissed);
    assert!(core.store.list_decisions(&project).unwrap().is_empty());
}

#[tokio::test]
async fn unstable_repeats_are_inconclusive_and_never_a_finding() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Alternate)));
    let run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Inconclusive);
    let report = run.report.as_ref().expect("a report");
    assert_eq!(report.confidence, orbyn_contracts::Confidence::Unstable);
    let reduced = report.reduced.as_ref().expect("a reduced failure");
    assert!(reduced.failures > 0 && reduced.failures < 3);
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .findings
            .is_empty()
    );
    assert!(run.error.is_some());
}

#[tokio::test]
async fn shrink_finds_the_smallest_failing_sequence_within_budget() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    // Only a target-first reply order fails; once reduced, the same reply order and fewer steps still fail.
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::ReverseOnly)));
    let run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Failed);
    let report = run.report.as_ref().expect("a report");
    let reduced = report.reduced.as_ref().expect("a reduced failure");
    // The base scenario has three steps; the reduced sequence is at most two (open + one select).
    assert!(reduced.steps.len() <= 2, "reduced to {:?}", reduced.steps);
    assert_eq!(reduced.failures, 3);
    let failing = report
        .results
        .iter()
        .find(|result| result.outcome == ScheduleOutcome::Fail)
        .expect("a failing schedule");
    assert_eq!(
        failing.violation,
        Some(orbyn_contracts::ViolationKind::BodyMismatch)
    );
    assert!(failing.earliest.is_some());
}

#[tokio::test]
async fn a_runner_error_is_inconclusive_and_never_a_finding() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Error)));
    let run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    let run = wait_run(&core, &project, &run.id).await;
    assert_eq!(run.status, RunStatus::Inconclusive);
    assert!(run.error.unwrap().contains("fixture"));
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .findings
            .is_empty()
    );
}

#[tokio::test]
async fn cancellation_and_a_changed_scenario_never_yield_a_pass() {
    let (_dir, core, project) = setup();
    let scenario = create(&core, &project);
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Blocked {
        started: started.clone(),
        release: release.clone(),
    })));
    // One live run per project.
    let first = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("the runner started");
    let second = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap_err();
    assert!(matches!(second, CoreError::Invalid(_)), "{second:?}");
    let cancelled = core
        .crew_counterexample_cancel(&project, &first.id)
        .unwrap();
    assert_eq!(cancelled.status, RunStatus::Cancelled);
    let after = wait_run(&core, &project, &first.id).await;
    assert_eq!(after.status, RunStatus::Cancelled);
    assert!(after.report.is_none());
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .findings
            .is_empty()
    );
    // A finished run cannot be cancelled; a fresh run whose scenario changes is stale.
    let second_started = Arc::new(Notify::new());
    let second_release = Arc::new(Notify::new());
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Blocked {
        started: second_started.clone(),
        release: second_release.clone(),
    })));
    let stale_run = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, None))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), second_started.notified())
        .await
        .expect("the runner started again");
    let mut revised_spec = spec();
    revised_spec.cache = ScenarioCache::Warm;
    core.crew_counterexample_revise(
        &project,
        &scenario.id,
        ScenarioRevise {
            title: "Switching reviews keeps the detail".into(),
            spec: revised_spec,
            digest: scenario.digest.clone(),
        },
    )
    .unwrap();
    second_release.notify_waiters();
    let stale = wait_run(&core, &project, &stale_run.id).await;
    assert_eq!(stale.status, RunStatus::Stale);
    assert!(stale.report.is_none());
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .findings
            .is_empty()
    );
    assert!(matches!(
        core.crew_counterexample_cancel(&project, &stale_run.id),
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn a_draft_scenario_can_be_run_but_a_retired_one_cannot() {
    let (_dir, core, project) = setup();
    let draft = core
        .crew_counterexample_create(&project, draft("Draft check"), false)
        .unwrap();
    core.set_counterexample_runner_for_test(Some(FakeRunner::new(Mode::Pass)));
    let run = core
        .crew_counterexample_start(&project, &draft.id, start_body(&draft, None))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &run.id).await.status,
        RunStatus::Passed
    );
    // A retired scenario cannot run until it is revised or recreated.
    let retired = core
        .crew_counterexample_retire(
            &project,
            &draft.id,
            ScenarioDecision {
                digest: draft.digest.clone(),
            },
        )
        .unwrap();
    assert_eq!(retired.status, orbyn_contracts::ScenarioStatus::Retired);
    assert!(matches!(
        core.crew_counterexample_start(&project, &draft.id, start_body(&retired, None))
            .await,
        Err(CoreError::Invalid(_))
    ));
}
