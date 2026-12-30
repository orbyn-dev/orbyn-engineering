//! Cross-feature unattended integration tests for `#6037` across all 6 workflows.

use std::fs;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use orbyn_contracts::{
    AutonomousJobStatus, AutonomousMaintenanceMode, AutonomousTriggerRequest, AutonomousWorkflow,
    FindingState, ImmunityRuleState, ImmunityVerdict, IntentDebugRequest, NeedsYouKind,
    ProviderHoldReason, RealityComplexityOutcome, RunStatus, TimeMachineReplayStatus,
};
use tokio::sync::watch;

use super::autonomous_helpers::{BridgeOutcome, admit_bridge_job, bridge_req, finish_bridge_job};
use super::autonomous_pilot_support::{PilotEnv, wait_until};
use super::is_revision_evidence_current;
use super::six_workflows_support::{
    BridgeDriver, MockImmunityEval, assert_briefing_six_workflows,
    assert_continuous_mode_and_holds, complexity_checks, configure_all_workflows, immunity_event,
    immunity_rule, late_write_rehearsal_req, setup_cache_history_and_decision,
    setup_complexity_run,
};
use crate::error::CoreError;
use crate::testing::git;

#[tokio::test]
async fn single_setup_six_workflows_unattended_end_to_end() {
    let mut env = PilotEnv::open_with(false, true, |r| Arc::new(BridgeDriver(r))).await;
    let reality_run_id = setup_complexity_run(&env);
    let (cache_commit, head, decision_id) = setup_cache_history_and_decision(&env);
    env.head = head.clone();
    configure_all_workflows(&env, AutonomousMaintenanceMode::Autonomous);

    // 1. Counterexamples provisional -> finding -> isolated repair + separate verification.
    let scenario = env.draft("Unattended six-workflow counterexample");
    let cx_run = env.start_provisional(&scenario).await.unwrap();
    assert_eq!(env.wait_run(&cx_run.id).await.status, RunStatus::Failed);
    wait_until(
        || {
            env.core
                .store
                .counterexample_finding_for_run(&env.project, &cx_run.id)
                .unwrap()
                .is_some_and(|f| f.state == FindingState::Verified)
        },
        "verified finding",
    )
    .await;

    // 2. Bug Immunity (#6028): ConfirmedFixEvent -> provisional eval (never auto-promoted).
    let imm_rule = env
        .core
        .crew_immunity_propose_rule(&env.project, immunity_rule("rule-6028", &head))
        .unwrap();
    assert_eq!(imm_rule.state, ImmunityRuleState::Proposed);
    let imm_ev = MockImmunityEval {
        reproduce_failure: false,
    };
    let imm_res = env
        .core
        .dispatch_autonomous_bug_immunity(
            &env.project,
            &immunity_event("rule-6028", &head, &cache_commit),
            Some(&imm_ev),
        )
        .await
        .unwrap();
    assert_eq!(imm_res[0].0.decision, "admit");
    assert_eq!(
        imm_res[0].1.as_ref().unwrap().verdict,
        ImmunityVerdict::FixVerifiedWithControls
    );
    assert_eq!(
        env.core
            .store
            .crew_immunity_rule(&env.project, "rule-6028")
            .unwrap()
            .state,
        ImmunityRuleState::Proposed
    );

    // 3. Future State Simulator (#6030): disposable SQLite rehearsal, live profiles untouched.
    let (fs_out, fs_resp) = env
        .core
        .dispatch_autonomous_future_state(
            &env.project,
            &["crates/orbyn-store/migrations/001.sql"],
            &head,
            None,
        )
        .await
        .unwrap();
    assert_eq!(fs_out.unwrap().decision, "admit");
    assert!(fs_resp.unwrap().clean_control_passed);
    assert!(env.core.store.execution_profiles().unwrap().is_empty());

    // 4. Intent Debugger (#6032): read-only decision check, human_amendment_required.
    let id_res = env
        .core
        .dispatch_autonomous_intent_debug(&env.project, &["cache.rs".into()], &head, None)
        .unwrap();
    assert_eq!(id_res[0].0.decision, "admit");
    assert!(id_res[0].1.as_ref().unwrap().human_amendment_required);
    assert_eq!(
        env.core
            .crew_decisions_project(&env.project)
            .unwrap()
            .decisions[0]
            .id,
        decision_id
    );

    // 5. Complexity Reduction (#6034): Reality complexity check, human_adoption_required.
    let (cx_out, cx_rep) = env
        .core
        .dispatch_autonomous_complexity(
            &env.project,
            &reality_run_id,
            &head,
            true,
            12,
            8,
            Some(complexity_checks()),
        )
        .await
        .unwrap();
    assert_eq!(cx_out.unwrap().decision, "admit");
    let cx_rep = cx_rep.unwrap();
    assert!(cx_rep.human_adoption_required);
    let helper_id = cx_rep
        .candidates
        .iter()
        .find(|c| c.worktree_branch == "cand-helper")
        .unwrap()
        .candidate_id
        .as_str();
    assert_eq!(cx_rep.recommended_candidate.as_deref(), Some(helper_id));

    // 6. Time Machine (#6036): disposable Git replay, source untouched.
    let (tm_out, tm_rep) = env
        .core
        .dispatch_autonomous_time_machine(&env.project, &head, &cache_commit, Some("HEAD"), true)
        .await
        .unwrap();
    assert_eq!(tm_out.unwrap().decision, "admit");
    assert!(tm_rep.unwrap().source_repo_untouched);

    // Return Briefing surfaces all 6 workflows; prov-exec spend row never leaks into verified_outcomes.
    assert_briefing_six_workflows(&env, &head);
    assert!(env.core.crew_needs_you().unwrap().items.is_empty());
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn operating_modes_observe_autonomous_and_continuous() {
    let mut env = PilotEnv::open_with(false, false, |r| Arc::new(BridgeDriver(r))).await;
    let (cache_commit, head, _) = setup_cache_history_and_decision(&env);
    env.head = head.clone();

    // Observe mode: provisional & non-mutating checks run; Counterexamples repairs are blocked.
    configure_all_workflows(&env, AutonomousMaintenanceMode::Observe);
    assert_eq!(
        env.reg("obs-repair", "feat-1").status,
        AutonomousJobStatus::Blocked
    );
    let obs_run = env
        .start_provisional(&env.draft("Observe check"))
        .await
        .unwrap();
    assert_eq!(env.wait_run(&obs_run.id).await.status, RunStatus::Failed);
    let obs_finding = env.wait_finding(&obs_run.id).await;
    assert_eq!(obs_finding.state, FindingState::Open);
    assert!(obs_finding.assignment.is_none());

    let (fs_out, fs_resp) = env
        .core
        .dispatch_autonomous_future_state(
            &env.project,
            &["crates/orbyn-store/schema.rs"],
            &head,
            None,
        )
        .await
        .unwrap();
    assert_eq!(fs_out.unwrap().decision, "admit");
    assert!(fs_resp.unwrap().clean_control_passed);

    let (tm_out, tm_rep) = env
        .core
        .dispatch_autonomous_time_machine(&env.project, &head, &cache_commit, Some("HEAD"), true)
        .await
        .unwrap();
    assert_eq!(tm_out.unwrap().decision, "admit");
    assert!(tm_rep.unwrap().source_repo_untouched);

    // Autonomous mode: isolated repair + separate verification passes.
    env.runner.auto_fix.store(true, Ordering::SeqCst);
    configure_all_workflows(&env, AutonomousMaintenanceMode::Autonomous);
    let auto_run = env
        .start_provisional(&env.draft("Auto repair"))
        .await
        .unwrap();
    assert_eq!(env.wait_run(&auto_run.id).await.status, RunStatus::Failed);
    wait_until(
        || {
            env.core
                .store
                .counterexample_finding_for_run(&env.project, &auto_run.id)
                .unwrap()
                .is_some_and(|f| f.state == FindingState::Verified)
        },
        "autonomous repair verified",
    )
    .await;
    let assign = env.wait_finding(&auto_run.id).await.assignment.unwrap();
    assert_ne!(assign.owner_bot_id, assign.verifier_bot_id.unwrap());

    // Continuous mode: non-Continuous blocks; Continuous executes real revalidation, coalesces
    // duplicates, keeps bookkeeping ticks out of verified_outcomes, and honors holds/revocation.
    assert_continuous_mode_and_holds(&env).await;
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn finish_bridge_job_distinguishes_cancelled_and_settles_on_ok_error() {
    let env = PilotEnv::open_with(false, false, |r| Arc::new(BridgeDriver(r))).await;
    configure_all_workflows(&env, AutonomousMaintenanceMode::Autonomous);

    let req_c = bridge_req(
        AutonomousWorkflow::FutureStateSimulator,
        &env.head,
        "storage_change",
        "cancel-test-digest".into(),
        None,
    );
    let (out_c, admitted_c) =
        admit_bridge_job(&env.core, &env.project, req_c, "running", None).unwrap();
    assert!(admitted_c);
    finish_bridge_job(
        &env.core,
        &env.project,
        out_c.job_key.as_deref(),
        Ok(()),
        "fail",
        |()| Ok(BridgeOutcome::Cancelled("cancelled run".into())),
    )
    .unwrap();
    let job_c = env
        .jobs()
        .into_iter()
        .find(|j| Some(&j.job_key) == out_c.job_key.as_ref())
        .unwrap();
    assert_eq!(job_c.status, AutonomousJobStatus::Cancelled);

    let req_e = bridge_req(
        AutonomousWorkflow::IntentDebugger,
        &env.head,
        "dependency_change",
        "err-test-digest".into(),
        None,
    );
    let (out_e, admitted_e) =
        admit_bridge_job(&env.core, &env.project, req_e, "running", None).unwrap();
    assert!(admitted_e);
    let res = finish_bridge_job(
        &env.core,
        &env.project,
        out_e.job_key.as_deref(),
        Ok(()),
        "invariant failed",
        |()| Err(CoreError::Internal("invariant violated".into())),
    );
    assert!(res.is_err());
    let job_e = env
        .jobs()
        .into_iter()
        .find(|j| Some(&j.job_key) == out_e.job_key.as_ref())
        .unwrap();
    assert_eq!(job_e.status, AutonomousJobStatus::Escalated);
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn bug_immunity_to_future_state_cross_feature_replay_and_revision_invalidation() {
    let mut env = PilotEnv::open_with(false, false, |r| Arc::new(BridgeDriver(r))).await;
    let head = env.head.clone();
    configure_all_workflows(&env, AutonomousMaintenanceMode::Autonomous);

    env.core
        .crew_immunity_propose_rule(&env.project, immunity_rule("rule-handoff", &head))
        .unwrap();
    let failing_eval = MockImmunityEval {
        reproduce_failure: true,
    };
    let imm_res = env
        .core
        .dispatch_autonomous_bug_immunity(
            &env.project,
            &immunity_event("rule-handoff", &head, &head),
            Some(&failing_eval),
        )
        .await
        .unwrap();
    let imm_rep = imm_res[0].1.as_ref().unwrap();
    assert_eq!(imm_rep.verdict, ImmunityVerdict::FailureReproducedTwice);
    assert!(imm_rep.attack_reproduced_twice && imm_rep.minimized_steps.is_some());

    // Translate OwnershipHandoff late-write boundary to a disposable SQLite profile migration rehearsal.
    let late_write_req = late_write_rehearsal_req(&head);
    let (_tx1, rx1) = watch::channel(false);
    let (_tx2, rx2) = watch::channel(false);
    let r1 = env
        .core
        .crew_futures_run_rehearsal(&env.project, late_write_req.clone(), rx1)
        .await
        .unwrap();
    let r2 = env
        .core
        .crew_futures_run_rehearsal(&env.project, late_write_req, rx2)
        .await
        .unwrap();
    assert!(r1.valid_for_revision && r2.valid_for_revision && r1.first_divergent_write.is_some());
    assert_eq!(r1.first_divergent_write, r2.first_divergent_write);

    // Advance real Git HEAD -> invalidates earlier rehearsal evidence & blocks stale trigger.
    let new_head = env.git_commit("advance-head-after-rehearsal");
    assert!(!is_revision_evidence_current(&r1.revision, &new_head));
    let (live_rev, fresh) = env
        .core
        .verify_project_revision_current(&env.project, &r1.revision)
        .unwrap();
    assert_eq!(live_rev, new_head);
    assert!(!fresh);
    assert_eq!(
        env.reg_at(&head, "stale-after-head", "feat-stale").status,
        AutonomousJobStatus::Blocked
    );
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn intent_debugger_time_machine_and_complexity_reality_cross_feature() {
    let mut env = PilotEnv::open_with(false, false, |r| Arc::new(BridgeDriver(r))).await;
    let reality_run_id = setup_complexity_run(&env);
    let (cache_commit, head, decision_id) = setup_cache_history_and_decision(&env);
    env.head = head.clone();
    configure_all_workflows(&env, AutonomousMaintenanceMode::Autonomous);

    let h0 = git(&env.project_dir, &["rev-parse", "HEAD"]).stdout;
    let r0 = git(&env.project_dir, &["rev-list", "--all"]).stdout;
    let cache0 = fs::read(env.project_dir.join("cache.rs")).unwrap();

    let id_res = env
        .core
        .dispatch_autonomous_intent_debug(
            &env.project,
            &["cache.rs".into()],
            &head,
            Some(IntentDebugRequest::default()),
        )
        .unwrap();
    assert!(id_res[0].1.as_ref().unwrap().human_amendment_required);

    let (_tm_out, tm_rep) = env
        .core
        .dispatch_autonomous_time_machine(&env.project, &head, &cache_commit, Some("HEAD"), true)
        .await
        .unwrap();
    let tm_rep = tm_rep.unwrap();
    assert!(tm_rep.source_repo_untouched && tm_rep.first_incompatible_commit.is_some());
    assert_eq!(tm_rep.status, TimeMachineReplayStatus::StoppedIncompatible);
    assert!(tm_rep.surviving_tree_paths.iter().any(|p| p == "search.rs"));
    assert_eq!(git(&env.project_dir, &["rev-parse", "HEAD"]).stdout, h0);
    assert_eq!(git(&env.project_dir, &["rev-list", "--all"]).stdout, r0);
    assert_eq!(fs::read(env.project_dir.join("cache.rs")).unwrap(), cache0);
    let decisions = env
        .core
        .crew_decisions_project(&env.project)
        .unwrap()
        .decisions;
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].id, decision_id);

    let (_cx_out, cx_rep) = env
        .core
        .dispatch_autonomous_complexity(
            &env.project,
            &reality_run_id,
            &head,
            true,
            14,
            10,
            Some(complexity_checks()),
        )
        .await
        .unwrap();
    let cx_rep = cx_rep.unwrap();
    assert!(cx_rep.human_adoption_required);
    let helper_id = cx_rep
        .candidates
        .iter()
        .find(|c| c.worktree_branch == "cand-helper")
        .unwrap()
        .candidate_id
        .as_str();
    assert_eq!(cx_rep.recommended_candidate.as_deref(), Some(helper_id));
    assert_eq!(
        cx_rep
            .candidates
            .iter()
            .find(|c| c.worktree_branch == "cand-shortcut")
            .unwrap()
            .outcome,
        RealityComplexityOutcome::Rejected
    );
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn adversarial_unattended_controls_across_workflows() {
    let env = PilotEnv::open_with(false, false, |r| Arc::new(BridgeDriver(r))).await;
    configure_all_workflows(&env, AutonomousMaintenanceMode::Autonomous);

    // 1. Duplicate event -> single logical job.
    let first = env.reg("dup-digest", "feat-dup");
    let dup = env.reg("dup-digest", "feat-dup");
    assert_eq!(first.decision, "admit");
    assert_eq!(dup.decision, "coalesce_duplicate");
    assert_eq!(first.job_key, dup.job_key);

    // 2. Service restart mid-replay -> safe reconcile, no repeated external effects.
    let key_uncertain = first.job_key.unwrap();
    let key_safe = env.reg("safe-digest", "feat-safe").job_key.unwrap();
    let key_done = env.reg("done-digest", "feat-done").job_key.unwrap();
    env.mark_running(&key_uncertain, true, false);
    env.mark_running(&key_safe, false, false);
    env.mark_running(&key_done, true, true);
    let env = env.reopen().await;
    let status_of = |k: &str| {
        env.jobs()
            .into_iter()
            .find(|j| j.job_key == k)
            .unwrap()
            .status
    };
    assert_eq!(
        status_of(&key_uncertain),
        AutonomousJobStatus::PausedUncertainEffect
    );
    assert_eq!(status_of(&key_safe), AutonomousJobStatus::Queued);
    assert_eq!(status_of(&key_done), AutonomousJobStatus::Completed);

    // 3. Temporary quota hold -> deferred while held, automatically resumes once cleared.
    let hold = env
        .core
        .store
        .record_crew_provider_hold(
            &env.project,
            "alpha",
            "default",
            ProviderHoldReason::RateLimit,
            "2099-01-01T00:00:00Z",
            "test",
        )
        .unwrap();
    let held_out = env
        .core
        .dispatch_autonomous_future_state(
            &env.project,
            &["crates/orbyn-store/migrations/002.sql"],
            &env.head,
            None,
        )
        .await
        .unwrap()
        .0
        .unwrap();
    assert_eq!(
        (held_out.decision.as_str(), held_out.status),
        ("defer", AutonomousJobStatus::Deferred)
    );

    env.core
        .store
        .clear_crew_provider_hold(&env.project, &hold.id, "test")
        .unwrap();
    let mut resume_req = crate::crew::futures::plan_migration_rehearsal_trigger(
        &["crates/orbyn-store/migrations/002.sql"],
        &env.head,
    )
    .unwrap();
    resume_req.budget_ms = Some(30_000);
    let (resumed_out, resumed_resp) = env
        .core
        .dispatch_autonomous_future_state(
            &env.project,
            &["crates/orbyn-store/migrations/002.sql"],
            &env.head,
            Some(resume_req),
        )
        .await
        .unwrap();
    assert_eq!(resumed_out.unwrap().decision, "admit");
    assert!(resumed_resp.unwrap().clean_control_passed);

    // 4. Two failed repairs -> single escalation in Needs You; routine outcomes stay in Return Briefing only.
    let fail_draft = env.draft("Two failed repairs escalate once");
    let fail_run = env.start_provisional(&fail_draft).await.unwrap();
    assert_eq!(env.wait_run(&fail_run.id).await.status, RunStatus::Failed);
    wait_until(
        || {
            env.core
                .store
                .counterexample_finding_for_run(&env.project, &fail_run.id)
                .unwrap()
                .is_some_and(|f| f.state == FindingState::Escalated)
        },
        "escalated after 2 attempts",
    )
    .await;
    assert_eq!(env.wait_finding(&fail_run.id).await.attempts, 2);
    let ny = env.core.crew_needs_you().unwrap();
    assert_eq!(
        ny.items
            .iter()
            .filter(|i| i.kind == NeedsYouKind::TaskNeedsPerson)
            .count(),
        1
    );
    let esc_req = AutonomousTriggerRequest {
        workflow: AutonomousWorkflow::Counterexamples,
        source_revision: env.head.clone(),
        trigger_origin: "reproducible_regression".into(),
        trigger_evidence_digest: "after-2-fails".into(),
        feature_key: Some(fail_draft.id.clone()),
        parent_job_key: None,
        schedule_bucket: None,
    };
    assert_eq!(
        env.core
            .trigger_autonomous_maintenance(&env.project, esc_req, None)
            .unwrap()
            .status,
        AutonomousJobStatus::Escalated
    );
    let briefing = env.core.crew_return_briefing(&env.project).unwrap();
    assert!(
        briefing
            .verified_outcomes
            .iter()
            .any(|i| i.title.contains("Future-State Simulator"))
    );
    assert!(!briefing.decisions_needing_attention.is_empty());

    // 5. Revoked grant -> zero unauthorized dispatch.
    env.core
        .revoke_autonomous_maintenance(&env.project, "person")
        .unwrap();
    assert_eq!(
        env.reg("after-revoke", "feat-rev").status,
        AutonomousJobStatus::Blocked
    );
    let rev_fs = env
        .core
        .dispatch_autonomous_future_state(
            &env.project,
            &["crates/orbyn-store/migrations/003.sql"],
            &env.head,
            None,
        )
        .await
        .unwrap();
    assert_eq!(rev_fs.0.unwrap().status, AutonomousJobStatus::Blocked);
    assert!(rev_fs.1.is_none());
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn autonomous_tip_replay_requires_explicit_permission_and_passing_tests() {
    use super::six_workflows_support::commit_file;
    use orbyn_contracts::{SetMaintenancePolicyRequest, TimeMachineCheckOutcome as Check};

    for (grant, passes, expected) in [
        (false, true, Check::NotRun),
        (true, false, Check::Failed),
        (true, true, Check::Passed),
    ] {
        let env = PilotEnv::open_with(true, false, |r| Arc::new(BridgeDriver(r))).await;
        let test = format!(
            "import test from 'node:test'; import assert from 'node:assert/strict'; test('parent', () => assert.ok({passes}));"
        );
        commit_file(&env.project_dir, "src/parent.test.mjs", &test, "parent");
        let tip = commit_file(
            &env.project_dir,
            "src/parent.test.mjs",
            "throw Error('wrong revision');",
            "regression",
        );
        let tool = if grant {
            "time_machine_node_test"
        } else {
            "cargo_test"
        };
        let policy: SetMaintenancePolicyRequest = serde_json::from_value(serde_json::json!({
            "mode": "autonomous", "enabledWorkflows": ["time_machine"],
            "allowedTools": [tool], "allowedPaths": ["src/"], "allowedRoles": ["builder"],
            "approvedRunnerDigest": "pilot-digest", "maxConcurrency": 1,
            "timeBudgetSecs": 1200, "costBudgetCents": 1000
        }))
        .unwrap();
        env.core
            .set_autonomous_maintenance_policy(&env.project, policy, "person")
            .unwrap();
        let (job, report) = env
            .core
            .dispatch_autonomous_time_machine(&env.project, &tip, &tip, Some("HEAD"), true)
            .await
            .unwrap();
        let report = report.unwrap();
        assert!(report.git_replay_ok);
        assert_eq!(report.test_status, expected);
        assert_eq!(report.behaviorally_verified, grant && passes);
        assert_eq!(report.verification_commands.is_empty(), !grant);
        let key = job.unwrap().job_key.unwrap();
        let saved = env.jobs().into_iter().find(|j| j.job_key == key).unwrap();
        assert_eq!(saved.receipt_confirmed, grant && passes);
        assert_eq!(
            saved.status,
            if grant && passes {
                AutonomousJobStatus::Completed
            } else {
                AutonomousJobStatus::Blocked
            }
        );
        env.core.runs.shutdown().await;
    }
}

#[tokio::test]
async fn stale_explicit_targets_never_switch_to_other_eligible_work() {
    use super::autonomous_helpers::cx_job;
    use super::six_workflows_support::seed_all_workflow_prereqs;
    use tokio_util::sync::CancellationToken;
    let mut env = PilotEnv::open_with(true, false, |r| Arc::new(BridgeDriver(r))).await;
    let (head, _, _) = seed_all_workflow_prereqs(&mut env);
    configure_all_workflows(&env, AutonomousMaintenanceMode::Autonomous);
    for (workflow, target) in [
        (AutonomousWorkflow::BugImmunity, "missing:billing"),
        (AutonomousWorkflow::BugImmunity, "escape:unknown"),
        (AutonomousWorkflow::IntentDebugger, "decision:missing"),
        (AutonomousWorkflow::IntentDebugger, "dep:missing"),
        (AutonomousWorkflow::ComplexityReduction, "missing-run"),
        (AutonomousWorkflow::TimeMachine, "missing-revision"),
    ] {
        let mut job = cx_job(
            "test".into(),
            &env.project,
            &head,
            "dependency_change",
            "stale".into(),
        );
        job.workflow = workflow;
        job.feature_key = Some(target.to_owned());
        let result = env
            .core
            .execute_autonomous_maintenance_job(
                &env.project,
                true,
                &job,
                None,
                &CancellationToken::new(),
            )
            .await;
        assert_eq!(result.status, AutonomousJobStatus::Blocked, "{target}");
        assert!(!result.receipt_confirmed);
    }
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn observe_producers_keep_the_bound_reality_run_across_revalidation_and_drift() {
    let mut env = PilotEnv::open_with(true, false, |r| Arc::new(BridgeDriver(r))).await;
    let (head, _, watcher) = super::six_workflows_support::seed_all_workflow_prereqs(&mut env);
    let run = env
        .core
        .store
        .list_reality_runs(&env.project)
        .unwrap()
        .remove(0);
    configure_all_workflows(&env, AutonomousMaintenanceMode::Observe);
    env.core
        .record_feature_revalidation(
            &env.project,
            &watcher,
            &head,
            true,
            Some("ci://pass/observe"),
        )
        .unwrap();
    let files = ["src/client.rs", "b.rs", "c.rs", "d.rs", "e.rs"].map(String::from);
    let affected = env
        .core
        .record_semantic_impact_drift(&env.project, &files)
        .unwrap();
    assert!(affected.iter().any(|feat| feat.id == watcher));
    let jobs: Vec<_> = env
        .jobs()
        .into_iter()
        .filter(|j| j.workflow == AutonomousWorkflow::ComplexityReduction)
        .collect();
    assert_eq!(jobs.len(), 2);
    for job in jobs {
        assert_eq!(job.feature_key.as_deref(), Some(run.id.as_str()));
        assert_eq!(job.status, AutonomousJobStatus::Queued);
    }
    env.core.runs.shutdown().await;
}
