//! Mandatory 10-step unattended Counterexamples pilot + ALL 9 adversarial control tests.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use async_trait::async_trait;
use orbyn_contracts::{
    AuthState, AutonomousJobStatus, AutonomousMaintenanceMode, EngineCapabilities, EngineTier,
    FindingState, NeedsYouKind, PermissionMode, RunStatus, ScenarioStatus,
};
use tokio::sync::mpsc;

use super::autonomous_pilot_support::{PilotEnv, PilotRunner, wait_until};
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use crate::error::Result;

pub(super) struct PilotDriver(pub(super) Arc<PilotRunner>);

#[async_trait]
impl EngineDriver for PilotDriver {
    fn descriptor(&self) -> EngineDescriptor {
        let caps = EngineCapabilities {
            streaming: true,
            approvals: true,
            resume: true,
            mcp: true,
            sandbox: true,
            managed: true,
            permission_modes: PermissionMode::ALL.to_vec(),
            ..Default::default()
        };
        EngineDescriptor {
            id: "alpha".into(),
            name: "Alpha".into(),
            tier: EngineTier::Acp,
            capabilities: caps,
        }
    }
    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: std::env::current_exe().ok(),
            version: Some("1".into()),
            auth: Some(AuthState::NotApplicable),
            ..Default::default()
        }
    }
    async fn models(&self) -> Result<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }
    async fn start_run(&self, spec: RunSpec, tx: mpsc::Sender<EngineEvent>) -> Result<RunHandle> {
        Ok(self.0.start_worker(spec, tx))
    }
}

#[tokio::test]
async fn unattended_counterexamples_pilot_end_to_end() {
    let env = PilotEnv::open_with(false, true, |r| Arc::new(PilotDriver(r))).await;
    env.set_mode(AutonomousMaintenanceMode::Autonomous);

    let scenario = env.draft("Provisional detail identity check");
    assert_eq!(scenario.status, ScenarioStatus::Draft);
    let run = env.start_provisional(&scenario).await.unwrap();
    let finished = env.wait_run(&run.id).await;
    assert_eq!(finished.status, RunStatus::Failed);
    assert!(
        finished
            .report
            .as_ref()
            .is_some_and(|r| r.reduced.is_some())
    );

    wait_until(
        || {
            let v = env
                .core
                .store
                .counterexample_finding_for_run(&env.project, &run.id)
                .unwrap()
                .is_some_and(|f| f.state == FindingState::Verified);
            let d = env.jobs().iter().any(|j| {
                j.feature_key.as_deref() == Some(scenario.id.as_str())
                    && j.status == AutonomousJobStatus::Completed
            });
            v && d
        },
        "verified finding and completed job",
    )
    .await;
    assert_eq!(
        env.core
            .store
            .counterexample_scenario(&env.project, &scenario.id, None)
            .unwrap()
            .status,
        ScenarioStatus::Draft
    );
    let finding = env.wait_finding(&run.id).await;
    let assign = finding.assignment.unwrap();
    assert_eq!(assign.verifier_bot_id.as_deref(), Some("reviewer"));
    assert_ne!(assign.owner_bot_id, assign.verifier_bot_id.unwrap());
    assert!(
        env.core
            .crew
            .channels
            .close_substantial_work(&env.thread_id)
            .is_err(),
        "scenario evidence must not approve Team work"
    );
    let ver = finding.verification.unwrap();
    assert!(ver.passed && ver.run_id.is_some() && ver.variation_run_id.is_some());

    for id in [ver.run_id.unwrap(), ver.variation_run_id.unwrap()] {
        let proof = env.wait_run(&id).await;
        assert_ne!(proof.revision, env.head);
        assert_eq!(Some(proof.revision.as_str()), assign.note.as_deref());
    }
    let briefing = env.core.crew_return_briefing(&env.project).unwrap();
    assert!(
        briefing
            .verified_outcomes
            .iter()
            .any(|i| i.source == "autonomous_maintenance"),
        "{briefing:?}"
    );

    // Observe mode runs provisional check & records finding with ZERO automatic repair.
    env.set_mode(AutonomousMaintenanceMode::Observe);
    env.runner.auto_fix.store(false, Ordering::SeqCst);
    env.runner.pass.store(false, Ordering::SeqCst);
    assert_eq!(env.reg("obs", "f-obs").status, AutonomousJobStatus::Blocked);
    let obs_run = env
        .start_provisional(&env.draft("Observe provisional check"))
        .await
        .unwrap();
    assert_eq!(env.wait_run(&obs_run.id).await.status, RunStatus::Failed);
    let obs_f = env.wait_finding(&obs_run.id).await;
    assert_eq!(obs_f.state, FindingState::Open);
    assert!(obs_f.assignment.is_none());

    // Continuous mode admits a scheduled revalidation tick.
    env.set_mode(AutonomousMaintenanceMode::Continuous);
    let tick = env.trig("scheduled_revalidation", "tick-1", None);
    assert_eq!(tick.decision, "admit");
    assert_eq!(tick.status, AutonomousJobStatus::Queued);
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn adversarial_controls_all_nine_hold_end_to_end() {
    let env = PilotEnv::open_with(false, false, |r| Arc::new(PilotDriver(r))).await;
    env.set_mode(AutonomousMaintenanceMode::Autonomous);

    // 1. Duplicate events -> single logical job (CoalesceDuplicate, 1 row).
    let first = env.reg("ev-dup", "feat-dup");
    let dup = env.reg("ev-dup", "feat-dup");
    assert_eq!(first.decision, "admit");
    assert_eq!(dup.decision, "coalesce_duplicate");
    assert_eq!(first.job_key, dup.job_key);
    assert_eq!(env.jobs().len(), 1);

    // 2. Real Core::open restart mid-run -> uncertain external effect pauses, safe requeues, confirmed completes.
    let key_a = first.job_key.unwrap();
    let key_b = env.reg("ev-safe", "feat-safe").job_key.unwrap();
    let key_c = env.reg("ev-done", "feat-done").job_key.unwrap();
    env.mark_running(&key_a, true, false);
    env.mark_running(&key_b, false, false);
    env.mark_running(&key_c, true, true);
    let env = env.reopen().await;
    let st = |e: &PilotEnv, k: &str| {
        e.jobs()
            .into_iter()
            .find(|j| j.job_key == k)
            .unwrap()
            .status
    };
    assert_eq!(st(&env, &key_a), AutonomousJobStatus::PausedUncertainEffect);
    assert_eq!(st(&env, &key_b), AutonomousJobStatus::Queued);
    assert_eq!(st(&env, &key_c), AutonomousJobStatus::Completed);

    // 3. Emergency pause cancels active/queued jobs & blocks new dispatches.
    assert!(
        env.core
            .pause_autonomous_maintenance(&env.project, true, "person")
            .unwrap()
            .paused
    );
    assert_eq!(st(&env, &key_b), AutonomousJobStatus::Cancelled);
    assert_eq!(
        env.reg("ev-paused", "feat-dup").status,
        AutonomousJobStatus::Blocked
    );
    env.core
        .pause_autonomous_maintenance(&env.project, false, "person")
        .unwrap();

    // 4. Exhausted budget (real persisted spend >= budget, zero override) -> blocked cleanly.
    env.set_mode_budget(AutonomousMaintenanceMode::Autonomous, 2);
    assert_eq!(
        env.reg("ev-budget", "feat-dup").status,
        AutonomousJobStatus::Blocked
    );
    let budget_draft = env.draft("Over budget check");
    assert!(env.start_provisional(&budget_draft).await.is_err());
    env.set_mode(AutonomousMaintenanceMode::Autonomous);

    // 5. Missing runner -> blocked, never a pass.
    env.core.set_counterexample_runner_for_test(None);
    assert_eq!(
        env.reg("ev-norun", "feat-dup").status,
        AutonomousJobStatus::Blocked
    );
    let draft = env.draft("No runner check");
    assert!(env.start_provisional(&draft).await.is_err());
    env.core
        .set_counterexample_runner_for_test(Some(env.runner.clone()));

    // 6. Failed verification -> 2 real attempts then 3rd escalates ONCE across reopen (no override).
    let esc_run = env.start_provisional(&draft).await.unwrap();
    assert_eq!(env.wait_run(&esc_run.id).await.status, RunStatus::Failed);
    let esc_pred = || {
        env.core
            .store
            .counterexample_finding_for_run(&env.project, &esc_run.id)
            .unwrap()
            .is_some_and(|f| f.state == FindingState::Escalated)
    };
    wait_until(esc_pred, "escalated").await;
    assert_eq!(env.wait_finding(&esc_run.id).await.attempts, 2);
    assert!(
        env.core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .any(|i| i.kind == NeedsYouKind::TaskNeedsPerson)
    );
    let env = env.reopen().await;
    let esc3 = env.reg("ev-3rd", &draft.id);
    assert_eq!(esc3.status, AutonomousJobStatus::Escalated);
    let esc_dup = env.reg("ev-3rd", &draft.id);
    assert_eq!(esc_dup.decision, "coalesce_duplicate");
    let br = env.core.crew_return_briefing(&env.project).unwrap();
    assert!(!br.decisions_needing_attention.is_empty());

    // 7. Stale revision (real moved git HEAD, zero override) -> rejected cleanly.
    let mut env = env;
    let old_head = env.head.clone();
    env.git_commit("advance");
    let stale = env.reg_at(&old_head, "ev-stale", "feat-dup");
    assert_eq!(stale.status, AutonomousJobStatus::Blocked);

    // 8. Cancellation -> active run stops cleanly without becoming a pass.
    env.runner.hold_cancel.store(true, Ordering::SeqCst);
    let cancel_draft = env.draft("Cancel mid run");
    let cancel_run = env.start_provisional(&cancel_draft).await.unwrap();
    env.core
        .crew_counterexample_cancel(&env.project, &cancel_run.id)
        .unwrap();
    assert_eq!(
        env.wait_run(&cancel_run.id).await.status,
        RunStatus::Cancelled
    );

    // 9. Recursive trigger attempts (`RepairOutcome` / `VerifierOutcome`) -> RecursiveRepairBlocked.
    for origin in ["repair_outcome", "verifier_outcome"] {
        let rec = env.trig(origin, &format!("ev-{origin}"), Some("feat-dup"));
        assert_eq!(rec.status, AutonomousJobStatus::Blocked);
        assert!(rec.reason.contains("recursive"), "{rec:?}");
    }

    // Revoked authorization blocks subsequent provisional execution too.
    let rev = env
        .core
        .revoke_autonomous_maintenance(&env.project, "person")
        .unwrap();
    assert!(rev.revoked);
    assert!(env.start_provisional(&cancel_draft).await.is_err());
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn skipped_repair_without_thread_releases_capacity_without_charging_an_attempt() {
    let env = PilotEnv::open_with(false, false, |r| Arc::new(PilotDriver(r))).await;
    env.set_mode(AutonomousMaintenanceMode::Autonomous);
    let scenario = env.draft("A threadless repair must not keep a slot");
    let run = env
        .core
        .crew_counterexample_start_provisional(
            &env.project,
            &scenario.id,
            orbyn_contracts::ScenarioRunStart {
                digest: scenario.digest.clone(),
                thread_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(env.wait_run(&run.id).await.status, RunStatus::Failed);
    let repair = || {
        env.jobs().into_iter().find(|j| {
            j.trigger_origin == "reproducible_regression"
                && j.feature_key.as_deref() == Some(&scenario.id)
        })
    };
    wait_until(
        || repair().is_some_and(|j| j.status == AutonomousJobStatus::Blocked),
        "skipped repair to settle",
    )
    .await;
    let job = repair().unwrap();
    assert!(!job.had_external_side_effect && !job.receipt_confirmed);
    assert_eq!((job.spent_time_secs, job.spent_cost_cents), (0, 0));
    assert!(env.wait_finding(&run.id).await.assignment.is_none());
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn cancellation_while_waiting_for_repair_dispatch_prevents_assignment() {
    let env = PilotEnv::open_with(false, false, |r| Arc::new(PilotDriver(r))).await;
    env.set_mode(AutonomousMaintenanceMode::Autonomous);
    let scenario = env.draft("A cancelled repair must not be assigned");
    let guard = env.core.crew.counterexamples.lock_repair_dispatch().await;
    let run = env.start_provisional(&scenario).await.unwrap();
    assert_eq!(env.wait_run(&run.id).await.status, RunStatus::Failed);
    let repair = || {
        env.jobs().into_iter().find(|j| {
            j.trigger_origin == "reproducible_regression"
                && j.feature_key.as_deref() == Some(&scenario.id)
        })
    };
    wait_until(|| repair().is_some(), "repair to reach dispatch lock").await;
    assert_eq!(repair().unwrap().status, AutonomousJobStatus::Queued);
    env.core
        .store
        .cancel_active_maintenance_jobs(&env.project, "stop", &crate::util::now())
        .unwrap();
    drop(guard);
    // The lock is FIFO, so the queued dispatch has finished when this guard is acquired.
    let guard = env.core.crew.counterexamples.lock_repair_dispatch().await;
    let job = repair().unwrap();
    assert_eq!(job.status, AutonomousJobStatus::Cancelled);
    assert!(!job.had_external_side_effect);
    assert!(env.wait_finding(&run.id).await.assignment.is_none());
    drop(guard);
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn passing_observations_from_an_unrelated_commit_cannot_verify_a_repair() {
    let env = PilotEnv::open_with(false, true, |r| Arc::new(PilotDriver(r))).await;
    env.set_mode(AutonomousMaintenanceMode::Autonomous);
    env.runner.wrong_build.store(true, Ordering::SeqCst);
    let scenario = env.draft("Mismatched repair build");
    let run = env.start_provisional(&scenario).await.unwrap();
    wait_until(
        || {
            env.core
                .store
                .counterexample_finding_for_run(&env.project, &run.id)
                .unwrap()
                .is_some_and(|f| f.state == FindingState::Escalated)
        },
        "blocked verification",
    )
    .await;
    let finding = env.wait_finding(&run.id).await;
    assert!(env.runner.pass.load(Ordering::SeqCst));
    assert!(finding.verification.is_none());
    assert_eq!(finding.attempts, 0);
    assert!(finding.assignment.unwrap().note.is_some());
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn cancelled_repair_cannot_resume_after_the_same_policy_is_restored() {
    let env = PilotEnv::open_with(false, true, |r| Arc::new(PilotDriver(r))).await;
    env.set_mode(AutonomousMaintenanceMode::Autonomous);
    env.runner.hold_verification.store(true, Ordering::SeqCst);
    let scenario = env.draft("Policy withdrawn during verification");
    let run = env.start_provisional(&scenario).await.unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        env.runner.verification_entered.notified(),
    )
    .await
    .unwrap();
    let repair = || {
        env.jobs()
            .into_iter()
            .find(|j| {
                j.trigger_origin == "reproducible_regression"
                    && j.feature_key.as_deref() == Some(&scenario.id)
            })
            .unwrap()
    };
    assert_eq!(repair().status, AutonomousJobStatus::Running);
    for paused in [true, false] {
        env.core
            .pause_autonomous_maintenance(&env.project, paused, "person")
            .unwrap();
    }
    assert_eq!(repair().status, AutonomousJobStatus::Cancelled);
    env.runner.verification_release.notify_one();
    wait_until(
        || {
            env.core
                .store
                .counterexample_finding_for_run(&env.project, &run.id)
                .unwrap()
                .is_some_and(|f| f.state == FindingState::Escalated)
        },
        "cancelled verification",
    )
    .await;
    assert!(env.wait_finding(&run.id).await.verification.is_none());
    assert_eq!(repair().status, AutonomousJobStatus::Cancelled);
    assert_eq!(env.runner.verification_calls.load(Ordering::SeqCst), 1);
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn revoked_then_reenabled_job_cannot_acquire_a_writer() {
    let env = PilotEnv::open_with(false, false, |r| Arc::new(PilotDriver(r))).await;
    env.set_mode(AutonomousMaintenanceMode::Observe);
    let scenario = env.draft("Revocation before worker launch");
    let run = env.start_provisional(&scenario).await.unwrap();
    let finding = env.wait_finding(&run.id).await;
    env.set_mode(AutonomousMaintenanceMode::Autonomous);
    let key = env.reg(&finding.digest, &scenario.id).job_key.unwrap();
    env.mark_running(&key, true, false);
    let task = "task-repair-revoked";
    env.core
        .store
        .counterexample_transition_finding(&env.project, &finding.id, "test-owner", |f| {
            f.state = FindingState::Assigned;
            f.assignment = Some(orbyn_contracts::RepairAssignment {
                owner_bot_id: "builder".into(),
                verifier_bot_id: Some("reviewer".into()),
                task_id: Some(task.into()),
                verifier_task_id: None,
                verification_started: false,
                note: None,
                assigned_at: crate::util::now(),
            });
            Ok(())
        })
        .unwrap();
    env.core
        .revoke_autonomous_maintenance(&env.project, "person")
        .unwrap();
    env.set_mode(AutonomousMaintenanceMode::Autonomous);
    let result = env
        .core
        .freeze_repair_checkout(task, "builder", &env.project_dir.to_string_lossy())
        .await;
    assert!(
        matches!(result, Err(crate::error::CoreError::Stale(ref text)) if text.contains("cancelled"))
    );
    assert!(
        env.wait_finding(&run.id)
            .await
            .assignment
            .unwrap()
            .note
            .is_none()
    );
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn scheduled_active_failure_records_a_finding_without_launching_a_writer() {
    let env = PilotEnv::open_with(false, true, |r| Arc::new(PilotDriver(r))).await;
    env.set_mode(AutonomousMaintenanceMode::Continuous);
    let spec = env.draft("Spec source").spec;
    super::production_automation_tests::corr(
        &env,
        "scheduled",
        "Keep the selected review visible.",
    );
    let scenario = env
        .core
        .crew_counterexample_create(
            &env.project,
            orbyn_contracts::ScenarioDraft {
                title: "Scheduled check only".into(),
                spec,
                thread_id: Some(env.thread_id.clone()),
                message_id: Some("scheduled:prompt".into()),
                decision_id: None,
            },
            true,
        )
        .unwrap();
    let guard = env.core.crew.counterexamples.lock_repair_dispatch().await;
    let run = env
        .core
        .counterexample_run_continuous_revalidation(
            &env.project,
            &scenario,
            Some("pilot-digest".into()),
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(run.status, RunStatus::Failed);
    tokio::task::yield_now().await;
    drop(guard);
    let guard = env.core.crew.counterexamples.lock_repair_dispatch().await;
    let finding = env.wait_finding(&run.id).await;
    assert_eq!(finding.thread_id.as_deref(), Some(env.thread_id.as_str()));
    assert!(finding.assignment.is_none());
    drop(guard);
    env.core.runs.shutdown().await;
}
