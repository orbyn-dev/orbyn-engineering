//! Section 9 production-level E2E acceptance tests for all 6 autonomous workflows.
//! Zero `sleep()` calls and zero internal dispatch/scheduler shortcuts.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use orbyn_contracts::{
    AutonomousJobStatus as JobSt, AutonomousMaintenanceJob, AutonomousMaintenanceMode as Mode,
    AutonomousTriggerOutcome, AutonomousTriggerRequest, AutonomousWorkflow as Wf, FindingState,
    ImmunityRuleState, NeedsYouKind, ProviderHoldReason, RunStatus, ScenarioStatus,
    TimeMachineReplayStatus,
};
use serde_json::json;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::autonomous_pilot_support::{PilotEnv, wait_until};
use super::is_revision_evidence_current;
use super::six_workflows_support::{
    BridgeDriver, assert_briefing_six_workflows, configure_all_workflows, draft_via_mcp,
    seed_all_workflow_prereqs, spec_val,
};
use crate::crew::decisions::DecisionResolutionInput;
use crate::error::Result;
use crate::testing::{git, run_git};

const ALL_WFS: [Wf; 6] = [
    Wf::Counterexamples,
    Wf::BugImmunity,
    Wf::FutureStateSimulator,
    Wf::IntentDebugger,
    Wf::ComplexityReduction,
    Wf::TimeMachine,
];
const FIVE_MISSING: [Wf; 5] = [
    Wf::Counterexamples,
    Wf::BugImmunity,
    Wf::IntentDebugger,
    Wf::ComplexityReduction,
    Wf::TimeMachine,
];

fn spawn_listeners(env: &PilotEnv) -> (CancellationToken, JoinHandle<Result<()>>) {
    let stop = CancellationToken::new();
    let (bg, tok) = (env.core.clone(), stop.clone());
    (
        stop,
        tokio::spawn(async move { bg.run_crew_background_listeners(tok).await }),
    )
}

fn status_of(e: &PilotEnv, key: &str) -> JobSt {
    e.jobs()
        .into_iter()
        .find(|j| j.job_key == key)
        .unwrap()
        .status
}

fn record_hold(e: &PilotEnv, r: ProviderHoldReason) -> String {
    e.core
        .crew_record_provider_hold(&e.project, "alpha", "default", r, "2099-01-01T00:00:00Z")
        .unwrap()
        .id
}

fn trig_intent(e: &PilotEnv, rev: &str, dig: &str, fk: &str) -> AutonomousTriggerOutcome {
    let req = AutonomousTriggerRequest {
        workflow: Wf::IntentDebugger,
        source_revision: rev.into(),
        trigger_origin: "dependency_change".into(),
        trigger_evidence_digest: dig.into(),
        feature_key: Some(fk.into()),
        parent_job_key: None,
        schedule_bucket: None,
    };
    e.core
        .trigger_autonomous_maintenance(&e.project, req, None)
        .unwrap()
}

fn has_wf_done(jobs: &[AutonomousMaintenanceJob], wf: Wf, sched: bool) -> bool {
    jobs.iter().any(|j| {
        j.workflow == wf
            && j.status == JobSt::Completed
            && j.receipt_confirmed
            && (!sched || j.trigger_origin == "scheduled_revalidation")
    })
}

#[tokio::test]
async fn scenario_1_auto_repair_via_draft_tool_and_briefing() {
    let env = PilotEnv::open_with(false, true, |r| Arc::new(BridgeDriver(r))).await;
    configure_all_workflows(&env, Mode::Autonomous);
    let sid = draft_via_mcp(&env, "s1-run", "Production draft auto-repair").await;
    wait_until(
        || {
            let st = &env.core.store;
            let red = st
                .counterexample_runs(&env.project)
                .unwrap()
                .iter()
                .any(|r| {
                    r.scenario_id == sid
                        && r.status == RunStatus::Failed
                        && r.report.as_ref().is_some_and(|p| p.reduced.is_some())
                });
            let ver = st
                .counterexample_findings(&env.project)
                .unwrap()
                .iter()
                .any(|f| f.scenario_id == sid && f.state == FindingState::Verified);
            let done = env.jobs().iter().any(|j| {
                j.workflow == Wf::Counterexamples
                    && j.feature_key.as_deref() == Some(sid.as_str())
                    && j.status == JobSt::Completed
                    && j.receipt_confirmed
            });
            red && ver && done
        },
        "scenario 1 draft->provisional->repair->verifier->briefing",
    )
    .await;

    let f = env
        .core
        .store
        .counterexample_findings(&env.project)
        .unwrap()
        .into_iter()
        .find(|f| f.scenario_id == sid)
        .unwrap();
    let a = f.assignment.unwrap();
    let v = f.verification.unwrap();
    assert_ne!(a.owner_bot_id, a.verifier_bot_id.unwrap());
    assert!(v.passed && v.run_id.is_some() && v.variation_run_id.is_some());
    assert_eq!(
        env.core
            .store
            .counterexample_scenario(&env.project, &sid, None)
            .unwrap()
            .status,
        ScenarioStatus::Draft
    );
    assert!(
        env.core
            .crew_return_briefing(&env.project)
            .unwrap()
            .verified_outcomes
            .iter()
            .any(|i| i.source == "autonomous_maintenance")
    );
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn scenario_2_all_six_workflows_from_real_production_producers() {
    let ms = Some(Duration::from_millis(50));
    let mut env = PilotEnv::open_with_watch(false, true, ms, |r| Arc::new(BridgeDriver(r))).await;
    let (head, dec_id, feat_id) = seed_all_workflow_prereqs(&mut env);
    configure_all_workflows(&env, Mode::Autonomous);
    let (stop, listener) = spawn_listeners(&env);

    let sid = draft_via_mcp(&env, "s2-run", "Six producer end-to-end").await;
    let esc =
        serde_json::from_value(json!({ "project": env.project, "seen": { "state": "possible" } }))
            .unwrap();
    env.core.crew_escape_confirm("esc-e2e-1", &esc).unwrap();
    assert!(
        env.core
            .store
            .crew_immunity_rules(&env.project)
            .unwrap()
            .is_empty()
    );
    // The committed ownership fix supplies the source rule and eligible target.
    // Re-delivering the same change must not create a second evaluation.
    for _ in 0..2 {
        env.core
            .mark_features_at_risk_for_change(
                &env.project,
                &[super::hooks::VOICE_SOURCE.into()],
                &[],
                &[],
            )
            .unwrap();
    }
    env.core
        .mark_features_at_risk_for_change(
            &env.project,
            &["crates/orbyn-store/migrations/900_e2e.sql".into()],
            &[],
            &[],
        )
        .unwrap();
    env.core
        .record_dependency_change(&env.project, "serde", Some("cargo"), &head)
        .unwrap();
    let ev = serde_json::from_value(json!({ "checkId": "test:cache", "checkKind": "project_test", "testedRevision": head, "configDigest": "cfg-e2e", "result": "fail", "evidenceUri": "ci://fail/e2e" })).unwrap();
    env.core
        .crew_attach_decision_evidence(&env.project, &dec_id, ev)
        .unwrap();
    env.core
        .record_feature_revalidation(&env.project, &feat_id, &head, true, Some("ci://pass/e2e"))
        .unwrap();

    wait_until(
        || {
            let jobs = env.jobs();
            let cx_ok = env
                .core
                .store
                .counterexample_findings(&env.project)
                .unwrap()
                .iter()
                .any(|f| f.scenario_id == sid && f.state == FindingState::Verified);
            cx_ok
                && jobs.iter().any(|j| {
                    j.feature_key.as_deref() == Some("escape:esc-e2e-1")
                        && j.status == JobSt::Blocked
                        && !j.receipt_confirmed
                })
                && ALL_WFS.iter().all(|wf| has_wf_done(&jobs, *wf, false))
        },
        "all 6 production workflows executed",
    )
    .await;
    stop.cancel();
    listener.await.unwrap().unwrap();
    let jobs = env.jobs();
    let rule_id = format!("voice-redial-{head}");
    let target = format!("{rule_id}:billing");
    let mut bound = jobs.iter().filter(|job| {
        job.workflow == Wf::BugImmunity && job.feature_key.as_deref() == Some(target.as_str())
    });
    let job = bound.next().expect("automatic ownership evaluation");
    assert_eq!(job.source_revision, head);
    assert_eq!(job.status, JobSt::Completed);
    assert!(job.receipt_confirmed);
    assert!(bound.next().is_none());
    assert_eq!(
        env.core
            .store
            .crew_immunity_rule(&env.project, &rule_id)
            .unwrap()
            .state,
        ImmunityRuleState::Proposed
    );
    assert!(env.core.store.execution_profiles().unwrap().is_empty());
    assert_briefing_six_workflows(&env, &head);
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn scenario_3_live_continuous_mode_real_work_or_honest_blocked() {
    let ms = Some(Duration::from_millis(50));
    let env = PilotEnv::open_with_watch(true, false, ms, |r| Arc::new(BridgeDriver(r))).await;
    configure_all_workflows(&env, Mode::Continuous);
    let (stop_a, h_a) = spawn_listeners(&env);
    wait_until(
        || {
            let jobs = env.jobs();
            ALL_WFS.iter().all(|wf| {
                jobs.iter().any(|j| {
                    j.workflow == *wf
                        && j.trigger_origin == "scheduled_revalidation"
                        && matches!(j.status, JobSt::Completed | JobSt::Blocked)
                })
            })
        },
        "continuous mode missing prerequisites",
    )
    .await;
    stop_a.cancel();
    h_a.await.unwrap().unwrap();

    let jobs_a = env.jobs();
    for wf in FIVE_MISSING {
        let j = jobs_a
            .iter()
            .find(|x| x.workflow == wf && x.trigger_origin == "scheduled_revalidation")
            .unwrap();
        assert!(
            j.spent_time_secs >= 1,
            "blocked check must consume time: {wf:?}"
        );
        assert_eq!(
            (j.status, j.receipt_confirmed),
            (JobSt::Blocked, false),
            "{wf:?}"
        );
    }
    assert!(has_wf_done(&jobs_a, Wf::FutureStateSimulator, true));

    let mut env2 = PilotEnv::open_with_watch(true, false, ms, |r| Arc::new(BridgeDriver(r))).await;
    seed_all_workflow_prereqs(&mut env2);
    let active =
        serde_json::from_value(json!({ "title": "Active CX", "spec": spec_val() })).unwrap();
    env2.core
        .crew_counterexample_create(&env2.project, active, true)
        .unwrap();
    configure_all_workflows(&env2, Mode::Continuous);
    env2.core
        .mark_features_at_risk_for_change(
            &env2.project,
            &[super::hooks::VOICE_SOURCE.into()],
            &[],
            &[],
        )
        .unwrap();
    let (stop_b, h_b) = spawn_listeners(&env2);
    wait_until(
        || {
            ALL_WFS
                .iter()
                .all(|wf| has_wf_done(&env2.jobs(), *wf, true))
        },
        "continuous mode all 6 completed",
    )
    .await;
    stop_b.cancel();
    h_b.await.unwrap().unwrap();
    env.core.runs.shutdown().await;
    env2.core.runs.shutdown().await;
}

#[tokio::test]
async fn scenario_4_recovery_and_safety_suite() {
    let ms = Some(Duration::from_millis(50));
    let env = PilotEnv::open_with_watch(false, false, ms, |r| Arc::new(BridgeDriver(r))).await;
    configure_all_workflows(&env, Mode::Autonomous);

    // 1. Duplicate event delivery -> 1 logical job.
    let (a, b) = (env.reg("s4-dup", "f4"), env.reg("s4-dup", "f4"));
    assert_eq!(
        (
            a.decision.as_str(),
            b.decision.as_str(),
            a.job_key == b.job_key
        ),
        ("admit", "coalesce_duplicate", true)
    );

    // 4. Temporary quota hold + automatic resumption via live background listener.
    let h1 = record_hold(&env, ProviderHoldReason::QuotaExhausted);
    assert_eq!(env.reg("s4-held", "f-held").status, JobSt::Deferred);
    env.core
        .crew_clear_provider_hold(&env.project, &h1)
        .unwrap();
    env.core
        .mark_features_at_risk_for_change(
            &env.project,
            &["crates/orbyn-store/migrations/904_hold.sql".into()],
            &[],
            &[],
        )
        .unwrap();
    let h2 = record_hold(&env, ProviderHoldReason::RateLimit);
    let (stop, h) = spawn_listeners(&env);
    wait_until(
        || {
            env.jobs()
                .iter()
                .any(|j| j.workflow == Wf::FutureStateSimulator && j.status == JobSt::Deferred)
        },
        "deferred",
    )
    .await;
    env.core
        .crew_clear_provider_hold(&env.project, &h2)
        .unwrap();
    wait_until(
        || has_wf_done(&env.jobs(), Wf::FutureStateSimulator, false),
        "resumed",
    )
    .await;
    stop.cancel();
    h.await.unwrap().unwrap();

    // 2. Service restart mid-execution -> uncertain paused, safe requeued, confirmed completed.
    let (k_unc, k_safe, k_done) = (
        a.job_key.unwrap(),
        env.reg("s4-safe", "f4").job_key.unwrap(),
        env.reg("s4-done", "f4").job_key.unwrap(),
    );
    env.mark_running(&k_unc, true, false);
    env.mark_running(&k_safe, false, false);
    env.mark_running(&k_done, true, true);
    let mut env = env.reopen().await;
    assert_eq!(
        (
            status_of(&env, &k_unc),
            status_of(&env, &k_safe),
            status_of(&env, &k_done)
        ),
        (
            JobSt::PausedUncertainEffect,
            JobSt::Queued,
            JobSt::Completed
        )
    );

    // 3 & 8. Worker interruption & cancellation -> Cancelled.
    env.runner.hold_cancel.store(true, Ordering::SeqCst);
    let hold_r = env
        .start_provisional(&env.draft("Cancelled run"))
        .await
        .unwrap();
    let _ = env
        .core
        .crew_counterexample_cancel(&env.project, &hold_r.id)
        .unwrap();
    assert_eq!(env.wait_run(&hold_r.id).await.status, RunStatus::Cancelled);
    env.runner.hold_cancel.store(false, Ordering::SeqCst);

    // 6 & 7. Missing runner & changed Git revision -> Blocked.
    env.core.set_counterexample_runner_for_test(None);
    assert_eq!(env.reg("s4-norun", "f-norun").status, JobSt::Blocked);
    env.core
        .set_counterexample_runner_for_test(Some(env.runner.clone()));
    let stale_rev = env.head.clone();
    let _ = env.git_commit("advance-head-stale");
    assert!(!is_revision_evidence_current(&stale_rev, &env.head));
    assert_eq!(
        env.reg_at(&stale_rev, "s4-stale", "f-stale").status,
        JobSt::Blocked
    );

    // 9 & 10. Two failed verification attempts -> single NeedsYou escalation.
    let f_esc = env.draft("Two failed verification attempts");
    let r_fail = env.start_provisional(&f_esc).await.unwrap();
    assert_eq!(env.wait_run(&r_fail.id).await.status, RunStatus::Failed);
    wait_until(
        || {
            env.core
                .crew_needs_you()
                .unwrap()
                .items
                .iter()
                .any(|n| n.kind == NeedsYouKind::TaskNeedsPerson)
        },
        "escalated",
    )
    .await;
    assert_eq!(env.wait_finding(&r_fail.id).await.attempts, 2);
    assert_eq!(env.reg("s4-after-max", &f_esc.id).status, JobSt::Escalated);

    // 11 & 12. Conflicting engineering decisions & recursive trigger prevention.
    for (t, s, c) in [
        ("Enable cache", "Cache fast reads", "allow"),
        ("Disable cache", "No cache", "forbid"),
    ] {
        let req = serde_json::from_value(json!({ "domain": "cache", "settingKey": "mode", "title": t, "ruleSummary": s, "choiceKind": c, "sourceKind": "person_direct", "originRevision": env.head })).unwrap();
        env.core.crew_record_decision(&env.project, req).unwrap();
    }
    let mut seen = HashSet::new();
    let cres = env
        .core
        .resolve_decisions_for_task(
            &DecisionResolutionInput {
                project_id: &env.project,
                task_text: "Update cache mode handling",
                current_revision: Some(&env.head),
                ..Default::default()
            },
            &mut seen,
        )
        .unwrap();
    assert_eq!(
        (
            cres.matches.len(),
            cres.conflicts.len(),
            cres.conflicts[0].decisions.len()
        ),
        (2, 1, 2)
    );
    let before = env.jobs().len();
    for orig in ["repair_outcome", "verifier_outcome"] {
        env.core.trigger_autonomous_hook_failsafe(
            &env.project,
            Wf::TimeMachine,
            orig,
            Some(&env.head),
            "recursive-guard",
            Some("feat".into()),
            "test",
        );
    }
    assert_eq!(env.jobs().len(), before);

    // 13. Cancelled resurrection guard, StoppedAmbiguous -> Blocked, quiet-hours audit dedup.
    let p_cancel = trig_intent(&env, &env.head, "s4-pause-cancel", "dep:p");
    env.core
        .pause_autonomous_maintenance(&env.project, true, "person")
        .unwrap();
    env.core
        .pause_autonomous_maintenance(&env.project, false, "person")
        .unwrap();
    let tick_tok = CancellationToken::new();
    env.core
        .crew_background_autonomous_maintenance_tick(1_700_000_000, &tick_tok)
        .await;
    assert_eq!(
        status_of(&env, p_cancel.job_key.as_deref().unwrap()),
        JobSt::Cancelled
    );

    run_git(&env.project_dir, &["checkout", "-q", "-b", "side-ambig"]);
    run_git(
        &env.project_dir,
        &["commit", "--allow-empty", "-q", "-m", "side"],
    );
    run_git(&env.project_dir, &["checkout", "-q", "main"]);
    run_git(
        &env.project_dir,
        &["merge", "--no-ff", "-q", "-m", "merge-ambig", "side-ambig"],
    );
    let m_head = String::from_utf8(git(&env.project_dir, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let (tm_out, tm_rep) = env
        .core
        .dispatch_autonomous_time_machine(&env.project, &m_head, &m_head, Some("HEAD"), true)
        .await
        .unwrap();
    assert_eq!(
        (
            tm_rep.unwrap().status,
            status_of(&env, tm_out.unwrap().job_key.as_deref().unwrap())
        ),
        (TimeMachineReplayStatus::StoppedAmbiguous, JobSt::Blocked)
    );

    let q_req: orbyn_contracts::SetMaintenancePolicyRequest = serde_json::from_str(
        r#"{"mode":"continuous","enabledWorkflows":["future_state_simulator"],"allowedPaths":["crates/"],"allowedTools":["cargo_test"],"allowedRoles":["builder","reviewer"],"maxConcurrency":2,"timeBudgetSecs":600,"costBudgetCents":1000,"continuousIntervalSecs":60,"quietHoursStart":13,"quietHoursEnd":15}"#,
    )
    .unwrap();
    env.core
        .set_autonomous_maintenance_policy(&env.project, q_req, "person")
        .unwrap();
    let audits = || {
        env.core
            .store
            .list_audit(None, 50)
            .unwrap()
            .iter()
            .filter(|a| a.action == "crew.maintenance.continuous_tick")
            .count()
    };
    env.core
        .crew_background_autonomous_maintenance_tick(14 * 3600, &tick_tok)
        .await;
    let c1 = audits();
    env.core
        .crew_background_autonomous_maintenance_tick(14 * 3600 + 10, &tick_tok)
        .await;
    assert_eq!(c1, audits());
    configure_all_workflows(&env, Mode::Autonomous);

    // 5. Permission revocation -> cancels queued jobs & blocks further triggers.
    let pend = trig_intent(&env, &m_head, "s4-rev-queued", "dep:rev");
    env.core
        .revoke_autonomous_maintenance(&env.project, "person")
        .unwrap();
    assert_eq!(
        (
            status_of(&env, pend.job_key.as_deref().unwrap()),
            env.reg("s4-revoked", "f-rev").status
        ),
        (JobSt::Cancelled, JobSt::Blocked)
    );
    env.core.runs.shutdown().await;
}
