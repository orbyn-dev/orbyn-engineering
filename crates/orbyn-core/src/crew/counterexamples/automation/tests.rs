//! Automatic repair owner dispatch: a repeatable finding queues one owner task and records the
//! distinct independent verifier from the Ready roster.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    Confidence, CounterexampleFixture, FindingState, NeedsYouKind, RunStatus, ScenarioRunStart,
    WorkspaceSetup,
};

use super::test_support::{
    VerifyRunner, save_team_profile, scenario_draft, stub_core, trusted_project,
};
use crate::Core;
use crate::testing::TempDir;

// The worker performs real file and store operations. A fixed number of scheduler
// turns can elapse before it finishes, especially on Windows. Keep polling through
// yields so we can also observe short-lived intermediate dispatch states.
async fn wait_for<T>(mut check: impl FnMut() -> Option<T>, what: &str) -> T {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Some(value) = check() {
                return value;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

pub(super) async fn wait_until(mut check: impl FnMut() -> bool, what: &str) {
    wait_for(|| check().then_some(()), what).await;
}

pub(super) async fn setup_team(dir: &TempDir) -> (Arc<Core>, String, orbyn_contracts::Thread) {
    let core = stub_core(dir);
    let (project, thread) = trusted_project(&core, dir, "automation");
    save_team_profile(&core, &project).await;
    let library = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(library.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    (core, project, thread)
}

pub(super) fn start_body(
    scenario: &orbyn_contracts::CounterexampleScenario,
    thread: &str,
) -> ScenarioRunStart {
    ScenarioRunStart {
        digest: scenario.digest.clone(),
        thread_id: Some(thread.to_owned()),
    }
}

pub(super) async fn wait_run(
    core: &Arc<Core>,
    project: &str,
    id: &str,
) -> orbyn_contracts::CounterexampleRun {
    wait_for(
        || {
            let run = core.crew_counterexample_run(project, id).unwrap();
            (!matches!(run.status, RunStatus::Running | RunStatus::Proposed)).then_some(run)
        },
        &format!("scenario run {id} to finish"),
    )
    .await
}

pub(super) fn has_pending_batches(core: &Arc<Core>, thread_id: &str) -> bool {
    let reg = core.crew.channel_runs.lock().unwrap();
    reg.wake.has_pending_batches(thread_id)
}

pub(super) fn session_plan_has_steps(core: &Arc<Core>, thread_id: &str) -> bool {
    core.store
        .session_plan(thread_id)
        .unwrap()
        .plan
        .is_some_and(|plan| !plan.steps.is_empty())
}

pub(super) fn finding_of(
    core: &Arc<Core>,
    project: &str,
) -> orbyn_contracts::CounterexampleFinding {
    let mut findings = core.store.counterexample_findings(project).unwrap();
    assert_eq!(findings.len(), 1, "{findings:?}");
    findings.remove(0)
}

#[tokio::test]
async fn automatic_owner_dispatch_selects_owner_and_verifier_on_finding_creation() {
    let dir = TempDir::new();
    let (core, project, thread) = setup_team(&dir).await;
    let runner = VerifyRunner::new(false, "verify-digest");
    core.set_counterexample_runner_for_test(Some(runner));
    let scenario = core
        .crew_counterexample_create(
            &project,
            scenario_draft("Switching reviews keeps the detail", None, None),
            true,
        )
        .unwrap();
    let started = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, &thread.id))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &started.id).await.status,
        RunStatus::Failed
    );
    wait_until(
        || {
            let finding = finding_of(&core, &project);
            finding.state == FindingState::Assigned
                && finding.assignment.as_ref().is_some_and(|a| {
                    a.task_id.is_some()
                        && a.owner_bot_id == "builder"
                        && a.verifier_bot_id.as_deref() == Some("reviewer")
                        && a.verifier_task_id.is_none()
                })
        },
        "the automatic repair dispatch",
    )
    .await;
    let bots = core.crew_thread_bots(&thread.id).unwrap();
    assert!(bots.bots.iter().any(|b| b.bot_id == "builder"), "{bots:?}");
    assert!(!has_pending_batches(&core, &thread.id));
    assert!(!session_plan_has_steps(&core, &thread.id));
    core.runs.shutdown().await;
}

#[tokio::test]
async fn calibration_and_test_scaffolding_findings_never_enter_automatic_dispatch() {
    let dir = TempDir::new();
    let (core, project, thread) = setup_team(&dir).await;
    let runner = VerifyRunner::new(false, "verify-digest");
    core.set_counterexample_runner_for_test(Some(runner));
    let mut draft = scenario_draft("Calibration fixture is scaffolding", None, None);
    draft.spec.fixture = CounterexampleFixture::ReviewsSwitchIdentityFixture;
    let scenario = core
        .crew_counterexample_create(&project, draft, true)
        .unwrap();
    let started = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, &thread.id))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &started.id).await.status,
        RunStatus::Failed
    );
    let finding = finding_of(&core, &project);
    core.counterexample_auto_dispatch_finding(&project, &finding.id)
        .await
        .unwrap();
    for _ in 0..500 {
        tokio::task::yield_now().await;
    }
    let finding = finding_of(&core, &project);
    assert_eq!(finding.state, FindingState::Open, "{finding:?}");
    assert!(finding.assignment.is_none(), "{finding:?}");
    assert!(!has_pending_batches(&core, &thread.id));
    assert!(!session_plan_has_steps(&core, &thread.id));
    core.runs.shutdown().await;
}

#[tokio::test]
async fn owner_task_settles_into_independent_verifier_dispatch() {
    let dir = TempDir::new();
    let (core, project, thread) = setup_team(&dir).await;
    let runner = VerifyRunner::new(false, "verify-digest");
    core.set_counterexample_runner_for_test(Some(runner));
    let scenario = core
        .crew_counterexample_create(
            &project,
            scenario_draft("Switching reviews keeps the detail", None, None),
            true,
        )
        .unwrap();
    let started = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, &thread.id))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &started.id).await.status,
        RunStatus::Failed
    );
    wait_until(
        || {
            let finding = finding_of(&core, &project);
            finding.state == FindingState::Assigned
                && finding
                    .assignment
                    .as_ref()
                    .is_some_and(|a| a.task_id.is_some())
        },
        "the automatic repair dispatch",
    )
    .await;
    wait_until(
        || {
            let finding = finding_of(&core, &project);
            finding.state == FindingState::Verifying
                && finding
                    .assignment
                    .as_ref()
                    .is_some_and(|a| a.verifier_task_id.is_some())
        },
        "the verifier bot dispatch",
    )
    .await;
    let finding = finding_of(&core, &project);
    let assignment = finding.assignment.unwrap();
    assert_ne!(assignment.task_id, assignment.verifier_task_id);
    assert_eq!(assignment.owner_bot_id, "builder");
    assert_eq!(assignment.verifier_bot_id.as_deref(), Some("reviewer"));
    let bots = core.crew_thread_bots(&thread.id).unwrap();
    assert!(bots.bots.iter().any(|b| b.bot_id == "reviewer"), "{bots:?}");
    assert!(!has_pending_batches(&core, &thread.id));
    assert!(!session_plan_has_steps(&core, &thread.id));
    core.runs.shutdown().await;
}

#[tokio::test]
async fn passing_unseen_variation_and_scenario_runs_verify_the_finding_with_runs_recorded() {
    let dir = TempDir::new();
    let (core, project, thread) = setup_team(&dir).await;
    let runner = VerifyRunner::new(false, "verify-digest");
    core.set_counterexample_runner_for_test(Some(runner.clone()));
    let scenario = core
        .crew_counterexample_create(
            &project,
            scenario_draft("Switching reviews keeps the detail", None, None),
            true,
        )
        .unwrap();
    let started = core
        .crew_counterexample_start(&project, &scenario.id, start_body(&scenario, &thread.id))
        .await
        .unwrap();
    assert_eq!(
        wait_run(&core, &project, &started.id).await.status,
        RunStatus::Failed
    );
    // The repair will be checked from fresh state against the unchanged scenario and one unseen
    // timing variation; both pass here.
    runner.set_pass(true);
    wait_until(
        || finding_of(&core, &project).state == FindingState::Verified,
        "the automated verification verdict",
    )
    .await;
    let verified = finding_of(&core, &project);
    assert_eq!(verified.attempts, 0);
    let verification = verified
        .verification
        .clone()
        .expect("a verification record");
    assert_eq!(verification.verifier_bot_id, "reviewer");
    assert!(verification.passed);
    assert!(verification.task_id.is_some());
    let run_id = verification.run_id.clone().expect("the scenario run");
    let variation_id = verification
        .variation_run_id
        .clone()
        .expect("the unseen variation run");
    assert_ne!(run_id, variation_id);
    for id in [&run_id, &variation_id] {
        let run = core.crew_counterexample_run(&project, id).unwrap();
        assert_eq!(run.status, RunStatus::Passed);
        assert_eq!(run.scenario_id, scenario.id);
        assert_eq!(run.scenario_version, scenario.version);
        assert_eq!(run.digest, scenario.digest);
        assert_eq!(run.thread_id.as_deref(), Some(thread.id.as_str()));
        let report = run.report.expect("a verification report");
        assert_eq!(report.schedules_run, 1);
        assert_eq!(report.results.len(), 1);
        assert_eq!(report.confidence, Confidence::Repeatable);
        assert_eq!(
            report.results[0].outcome,
            orbyn_contracts::ScheduleOutcome::Pass
        );
    }
    let labels: Vec<String> = [&run_id, &variation_id]
        .iter()
        .map(|id| {
            core.crew_counterexample_run(&project, id)
                .unwrap()
                .report
                .unwrap()
                .results[0]
                .label
                .clone()
        })
        .collect();
    assert!(
        labels.iter().any(|label| label == "unseen variation"),
        "{labels:?}"
    );
    // No escalation item appeared and no policy was written.
    let needs = core.crew_needs_you().unwrap();
    assert!(
        !needs
            .items
            .iter()
            .any(|item| item.id == verified.id || item.kind == NeedsYouKind::TaskNeedsPerson),
        "{needs:?}"
    );
    assert!(
        core.crew_decisions_project(&project)
            .unwrap()
            .decisions
            .is_empty()
    );
    core.runs.shutdown().await;
}

#[tokio::test]
async fn provisional_verifier_must_still_be_a_read_only_reviewer_at_launch() {
    use orbyn_contracts::CrewBotRole;
    let dir = TempDir::new();
    let (core, project, thread) = setup_team(&dir).await;
    let mut profile = super::test_support::team_profile(&project);
    profile.roster[0].worktree_isolated = true;
    core.crew_save_project_profile(&project, profile.clone())
        .await
        .unwrap();
    let (_, queued) = core
        .counterexample_auto_repair_bots(&project, true)
        .await
        .unwrap();
    assert!(core.current_repair_reviewer(&thread, &queued));

    profile.roster[1].role = CrewBotRole::Builder;
    core.crew_save_project_profile(&project, profile)
        .await
        .unwrap();
    assert!(!core.current_repair_reviewer(&thread, &queued));
    assert!(
        core.counterexample_auto_repair_bots(&project, true)
            .await
            .is_err()
    );
    let (_, fallback) = core
        .counterexample_auto_repair_bots(&project, false)
        .await
        .unwrap();
    assert_eq!(fallback.role, CrewBotRole::Builder);
    core.runs.shutdown().await;
}
