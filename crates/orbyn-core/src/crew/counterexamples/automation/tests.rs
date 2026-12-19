//! Automatic repair owner dispatch: a repeatable finding queues one owner task and records the
//! distinct independent verifier from the Ready roster.

use std::sync::Arc;

use orbyn_contracts::{
    CounterexampleFixture, FindingState, RunStatus, ScenarioRunStart, WorkspaceSetup,
};

use super::test_support::{
    VerifyRunner, save_team_profile, scenario_draft, stub_core, trusted_project,
};
use crate::Core;
use crate::testing::TempDir;

async fn wait_until(mut check: impl FnMut() -> bool, what: &str) {
    for _ in 0..40_000 {
        if check() {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("timed out waiting for {what}");
}

async fn setup_team(dir: &TempDir) -> (Arc<Core>, String, orbyn_contracts::Thread) {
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

fn start_body(
    scenario: &orbyn_contracts::CounterexampleScenario,
    thread: &str,
) -> ScenarioRunStart {
    ScenarioRunStart {
        digest: scenario.digest.clone(),
        thread_id: Some(thread.to_owned()),
    }
}

async fn wait_run(core: &Arc<Core>, project: &str, id: &str) -> orbyn_contracts::CounterexampleRun {
    let mut run = core.crew_counterexample_run(project, id).unwrap();
    for _ in 0..40_000 {
        run = core.crew_counterexample_run(project, id).unwrap();
        if !matches!(run.status, RunStatus::Running | RunStatus::Proposed) {
            return run;
        }
        tokio::task::yield_now().await;
    }
    run
}

fn has_pending_batches(core: &Arc<Core>, thread_id: &str) -> bool {
    let reg = core.crew.channel_runs.lock().unwrap();
    reg.wake.has_pending_batches(thread_id)
}

fn session_plan_has_steps(core: &Arc<Core>, thread_id: &str) -> bool {
    core.store
        .session_plan(thread_id)
        .unwrap()
        .plan
        .is_some_and(|plan| !plan.steps.is_empty())
}

fn finding_of(core: &Arc<Core>, project: &str) -> orbyn_contracts::CounterexampleFinding {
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
