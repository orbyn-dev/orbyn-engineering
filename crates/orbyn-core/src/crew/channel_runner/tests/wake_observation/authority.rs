use super::*;

#[tokio::test]
async fn protected_resume_clears_baseline_and_never_compares() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    let edge = WakeEdge::ReviewNotice {
        subject: "subject-1".into(),
        notice: "review:task-review:security:1".into(),
    };
    let first = record(&core, &project_id, &thread_id, edge.clone());
    assert_eq!(first.counters.baseline_unknown_candidates, 1);
    assert_eq!(first.baselines, 1);
    let baseline_before = core.wake_observation_baseline_count();
    assert_eq!(baseline_before, 1);
    core.enqueue_for_lead_wake(
        &thread_id,
        "<crew-goal-wake id=\"goal-observation\"/>\nResume.",
        WakeEdge::HumanResume {
            goal: "goal-observation".into(),
        },
    )
    .unwrap();
    let after_resume = core.wake_observation_snapshot(&project_id);
    assert_eq!(after_resume.counters.protected_candidates, 1);
    assert_eq!(after_resume.counters.protected_enqueued, 1);
    assert_eq!(after_resume.counters.automatic_candidates, 1);
    assert_eq!(
        after_resume.baselines, 0,
        "protected edge clears the baseline"
    );
    let protected = after_resume.records.last().unwrap();
    assert_eq!(protected.edge, "human_resume");
    assert_eq!(protected.class, "protected");
    assert_eq!(protected.condition, Some("edge_protected"));
    assert_eq!(protected.changed.len(), 0);
    let next = record(&core, &project_id, &thread_id, edge);
    assert_eq!(next.counters.baseline_unknown_candidates, 2);
    assert_eq!(next.counters.redundant_candidates, 0);
    assert_eq!(next.records.last().unwrap().class, "baseline_unknown");
    core.runs.shutdown().await;
}

#[tokio::test]
async fn redundant_candidate_needs_work_active_and_guidance_change_is_changed() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    insert_goal(
        &core,
        &thread_id,
        goal_with(vec![ci_wait_attempt()], Vec::new(), "", "patch"),
    );
    let edge = WakeEdge::CiRecheck;
    let first = record(&core, &project_id, &thread_id, edge.clone());
    assert_eq!(first.records[0].class, "baseline_unknown");
    let second = record(&core, &project_id, &thread_id, edge.clone());
    assert_eq!(second.records[1].class, "redundant_candidate");
    assert_eq!(second.counters.redundant_candidates, 1);
    assert_eq!(second.counters.saved_chief_calls_observed, 0);
    assert!(second.records[1].work_active);
    core.note_crew_human_message(&thread_id);
    let third = record(&core, &project_id, &thread_id, edge.clone());
    assert_eq!(third.records[2].class, "changed");
    assert_eq!(third.records[2].changed, vec!["guidance"]);
    assert_eq!(third.counters.changed_candidates, 1);
    assert_eq!(third.counters.redundant_candidates, 1);
}

#[tokio::test]
async fn idle_goal_candidate_is_unchanged_idle_not_redundant() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    insert_goal(
        &core,
        &thread_id,
        goal_with(Vec::new(), Vec::new(), "", "patch"),
    );
    let edge = WakeEdge::IdleGoal;
    let first = record(&core, &project_id, &thread_id, edge.clone());
    assert_eq!(first.records[0].class, "baseline_unknown");
    let second = record(&core, &project_id, &thread_id, edge);
    assert_eq!(second.records[1].class, "unchanged_idle");
    assert_eq!(second.records[1].condition, Some("work_idle"));
    assert_eq!(second.counters.unchanged_idle_candidates, 1);
    assert_eq!(second.counters.redundant_candidates, 0);
    assert!(!second.records[1].work_active);
}

#[tokio::test]
async fn permission_approval_budget_and_scope_changes_are_named_reasons() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    insert_goal(
        &core,
        &thread_id,
        goal_with(vec![ci_wait_attempt()], Vec::new(), "", "patch"),
    );
    let edge = WakeEdge::CiRecheck;
    let first = record(&core, &project_id, &thread_id, edge.clone());
    assert_eq!(first.records[0].class, "baseline_unknown");

    // Permission mode change.
    core.update_thread(
        &thread_id,
        &UpdateThread {
            permission_mode: Some(PermissionMode::Auto),
            ..Default::default()
        },
        "test",
    )
    .unwrap();
    let after_permission = record(&core, &project_id, &thread_id, edge.clone());
    let last = after_permission.records.last().unwrap();
    assert_eq!(last.class, "changed");
    assert_eq!(last.changed, vec!["permission_mode"]);

    // Approval row change (a pending approval on the lead thread).
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &thread_id,
            prompt: "ask",
            actor: "user",
        })
        .unwrap();
    core.store
        .create_approval(NewApproval {
            id: "approval-1".into(),
            run_id: run.id.clone(),
            engine: "alpha".into(),
            kind: ActionKind::Command,
            target: "echo".into(),
            summary: "run echo".into(),
            detail: json!({}),
            decision: PolicyDecision {
                effect: PolicyEffect::Ask,
                rule_id: None,
                source: "test".into(),
                reason: "test".into(),
            },
            via: None,
        })
        .unwrap();
    let after_approval = record(&core, &project_id, &thread_id, edge.clone());
    let last = after_approval.records.last().unwrap();
    assert_eq!(last.class, "changed");
    assert!(last.changed.contains(&"approvals"));
    let _ = core.store.finish_run(&run.id, RunState::Completed, None);

    // Budget context change (project turn_budget changes effective cap and window).
    let mut profile = test_profile(&project_id, test_bot(BotEffort::Default));
    profile.turn_budget = 40;
    core.crew_save_project_profile(&project_id, profile)
        .await
        .unwrap();
    let after_budget = record(&core, &project_id, &thread_id, edge.clone());
    let last = after_budget.records.last().unwrap();
    assert_eq!(last.class, "changed");
    assert!(last.changed.contains(&"budget"));

    // Channel write-scope change (owned paths on an active bot).
    let child = core
        .store
        .create_thread(NewThread {
            project_id: project_id.clone(),
            title: "Crew @builder".into(),
            engine: "alpha".into(),
            model: None,
            cwd: dir.path().join("project").to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(thread_id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    // M3: Order 2 adds `execution_policy` to ActiveChannelBotRun. When Order 2 lands on main,
    // add `execution_policy: Default::default()` to this literal and re-run the whole matrix.
    let active = |paths: Vec<String>| ActiveChannelBotRun {
        parent_thread_id: thread_id.clone(),
        project_id: project_id.clone(),
        bot_id: "builder".into(),
        bot_name: "Builder".into(),
        role: CrewBotRole::Builder,
        worktree_isolated: false,
        task_id: "task-scope".into(),
        depth: 0,
        origin: DelegationOrigin::ChiefOfStaff,
        batch_run_id: None,
        caller_thread_id: None,
        worktree: None,
        owned_paths: paths,
        engine: "alpha".into(),
        reports_subagents: false,
        native_subagents: Default::default(),
        waiting_approval: false,
        execution_policy: Default::default(),
        turn_budget: 20,
        turns_used: 0,
        step_count: 0,
        turn_budget_hit: false,
    };
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.active_by_child
            .insert(child.id.clone(), active(vec!["src/a.rs".into()]));
    }
    let _after_scope_add = record(&core, &project_id, &thread_id, edge.clone());
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.active_by_child
            .insert(child.id.clone(), active(vec!["src/b.rs".into()]));
    }
    let after_scope = record(&core, &project_id, &thread_id, edge);
    let last = after_scope.records.last().unwrap();
    assert_eq!(last.class, "changed");
    assert_eq!(
        last.changed,
        vec!["leases"],
        "an owned-path change is reported by leases only, not active_work"
    );
    core.runs.shutdown().await;
}

/// Progress counters, approval/budget-hit flags and the drain phase are progress, not plan:
/// mutating them (and moving the drain Acquiring -> Executing) must not flip a candidate to changed.
#[tokio::test]
async fn progress_and_drain_state_changes_do_not_change_the_plan() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    let child = core
        .store
        .create_thread(NewThread {
            project_id: project_id.clone(),
            title: "Crew @builder".into(),
            engine: "alpha".into(),
            model: None,
            cwd: dir.path().join("project").to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(thread_id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.active_by_child.insert(
            child.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: thread_id.clone(),
                project_id: project_id.clone(),
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: "task-progress".into(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: None,
                caller_thread_id: None,
                worktree: None,
                owned_paths: vec!["src/a.rs".into()],
                engine: "alpha".into(),
                reports_subagents: false,
                native_subagents: Default::default(),
                waiting_approval: false,
                execution_policy: Default::default(),
                turn_budget: 20,
                turns_used: 0,
                step_count: 0,
                turn_budget_hit: false,
            },
        );
    }
    // Acquiring fixes the recorded scope; the Executing transition below changes only the drain phase.
    core.crew
        .bot_drain
        .register_dormant(&thread_id, &project_id, "builder");
    core.crew
        .bot_drain
        .enqueue(orbyn_contracts::BotQueueItem {
            task_id: "task-progress".into(),
            thread_id: thread_id.clone(),
            project_id: project_id.clone(),
            bot_id: "builder".into(),
            prompt: "progress only".into(),
            cursor: 0,
            owned_paths: vec!["src/a.rs".into()],
            worktree_path: None,
            is_writer: false,
            depth: 0,
            origin: orbyn_contracts::DelegationOrigin::ChiefOfStaff,
            batch_run_id: None,
            provider: None,
            model: None,
            effort: None,
            enqueued_at: "2026-12-18T00:00:00Z".into(),
        })
        .unwrap();
    core.crew
        .bot_drain
        .try_acquire(&thread_id, "builder", 4)
        .unwrap();
    let edge = WakeEdge::ReviewNotice {
        subject: "subject-progress".into(),
        notice: "review:progress:1".into(),
    };
    let first = record(&core, &project_id, &thread_id, edge.clone());
    assert_eq!(first.records[0].class, "baseline_unknown");
    let second = record(&core, &project_id, &thread_id, edge.clone());
    assert_eq!(second.records[1].class, "redundant_candidate");
    assert!(second.records[1].work_active);
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        let entry = reg.active_by_child.get_mut(&child.id).unwrap();
        entry.turns_used = 7;
        entry.step_count = 3;
        entry.waiting_approval = true;
        entry.turn_budget_hit = true;
    }
    core.crew
        .bot_drain
        .grant_execution(&thread_id, "builder")
        .unwrap();
    let third = record(&core, &project_id, &thread_id, edge);
    let last = third.records.last().unwrap();
    assert_eq!(last.class, "redundant_candidate");
    assert_eq!(third.counters.changed_candidates, 0);
    assert_eq!(third.counters.redundant_candidates, 2);
    core.runs.shutdown().await;
}

#[tokio::test]
async fn unavailable_trigger_missing_fails_open_without_advancing_baseline() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    let pending = core.observe_wake_before(&thread_id, WakeEdge::CiRecheck);
    core.commit_wake_observation(pending, true);
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].class, "unavailable");
    assert_eq!(snapshot.records[0].condition, Some("trigger_missing"));
    assert!(snapshot.records[0].enqueued);
    assert_eq!(snapshot.counters.unavailable_candidates, 1);
    assert_eq!(snapshot.counters.automatic_candidates, 1);
    assert_eq!(snapshot.counters.automatic_enqueued, 1);
    assert_eq!(
        snapshot.baselines, 0,
        "unavailable never advances the baseline"
    );
    assert_eq!(snapshot.counters.saved_chief_calls_observed, 0);
}

#[tokio::test]
async fn archived_enqueue_failure_does_not_advance_baseline_or_count_saved_calls() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    core.update_thread(
        &thread_id,
        &UpdateThread {
            archived: Some(true),
            ..Default::default()
        },
        "test",
    )
    .unwrap();
    let before = core.store.crew_channel_wake_state().unwrap();
    let result = core.enqueue_for_lead_wake(
        &thread_id,
        "<crew-review task=\"t\" trust=\"data\">\nreview\n</crew-review>",
        WakeEdge::ReviewNotice {
            subject: "subject-fail".into(),
            notice: "review:task-fail:1".into(),
        },
    );
    assert!(result.is_err(), "archived thread must refuse the enqueue");
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].class, "baseline_unknown");
    assert!(!snapshot.records[0].enqueued);
    assert_eq!(snapshot.counters.automatic_candidates, 1);
    assert_eq!(snapshot.counters.automatic_enqueued, 0);
    assert_eq!(snapshot.counters.enqueue_failed, 1);
    assert_eq!(snapshot.counters.saved_chief_calls_observed, 0);
    assert_eq!(snapshot.baselines, 0);
    assert_eq!(core.store.crew_channel_wake_state().unwrap(), before);
}

#[tokio::test]
async fn restart_first_candidate_is_baseline_unknown_and_store_state_is_unchanged() {
    let dir = TempDir::new();
    let data_dir = dir.path().join("data");
    let (project_id, thread_id) = {
        let core = Arc::new(Core::open(test_config(data_dir.clone())).unwrap());
        register_stub_engine(&core, "alpha", Vec::new());
        core.runs.ensure_crew_bound(&core);
        let (project_id, thread_id) = setup(&dir, &core).await;
        let edge = WakeEdge::ReviewNotice {
            subject: "subject-restart".into(),
            notice: "review:restart:1".into(),
        };
        let first = record(&core, &project_id, &thread_id, edge);
        assert_eq!(first.counters.baseline_unknown_candidates, 1);
        assert_eq!(first.baselines, 1);
        let before = core.store.crew_channel_wake_state().unwrap();
        assert_eq!(before, None);
        (project_id, thread_id)
    };
    let core2 = Arc::new(Core::open(test_config(data_dir)).unwrap());
    register_stub_engine(&core2, "alpha", Vec::new());
    core2.runs.ensure_crew_bound(&core2);
    let snapshot_before = core2.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot_before.counters.automatic_candidates, 0);
    assert_eq!(snapshot_before.baselines, 0);
    let pending = core2.observe_wake_before(
        &thread_id,
        WakeEdge::ReviewNotice {
            subject: "subject-restart".into(),
            notice: "review:restart:1".into(),
        },
    );
    core2.commit_wake_observation(pending, true);
    let snapshot = core2.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].class, "baseline_unknown");
    assert_eq!(snapshot.counters.redundant_candidates, 0);
    assert_eq!(snapshot.baselines, 1);
    assert_eq!(core2.store.crew_channel_wake_state().unwrap(), None);
    core2.runs.shutdown().await;
}

#[tokio::test]
async fn direct_probe_and_protected_edges_do_not_write_wake_state_or_other_stores() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    insert_goal(
        &core,
        &thread_id,
        goal_with(vec![ci_wait_attempt()], Vec::new(), "", "patch"),
    );
    // Seed wake state that observation must leave untouched.
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&thread_id, "pending-run", "pending-task");
        reg.wake
            .on_parent_run_ended(&thread_id, "pending-run", RunState::Completed, 20);
        assert!(reg.wake.reserve_goal_wake(&thread_id, 20));
    }
    core.persist_crew_wake_state();
    let before = {
        let reg = core.crew.channel_runs.lock().unwrap();
        (
            reg.wake.consecutive_wakes_for(&thread_id),
            reg.wake.has_pending_batches(&thread_id),
            format!("{:?}", reg.wake.snapshot()),
        )
    };
    let settings_before = core.store.crew_channel_wake_state().unwrap();
    let queue_before = core.store.list_queue(&thread_id).unwrap().len();
    let events_before = core.store.events_after(&thread_id, 0, 500).unwrap().len();
    let goal_before = serde_json::to_value(core.store.crew_goal(&thread_id).unwrap()).unwrap();
    let audit_before = core
        .store
        .list_audit(Some(thread_id.as_str()), 200)
        .unwrap()
        .len();

    let pending = core.observe_wake_before(&thread_id, WakeEdge::CiRecheck);
    core.commit_wake_observation(pending, true);
    let pending = core.observe_wake_before(
        &thread_id,
        WakeEdge::HumanResume {
            goal: "goal-observation".into(),
        },
    );
    core.commit_wake_observation(pending, false);

    let after = {
        let reg = core.crew.channel_runs.lock().unwrap();
        (
            reg.wake.consecutive_wakes_for(&thread_id),
            reg.wake.has_pending_batches(&thread_id),
            format!("{:?}", reg.wake.snapshot()),
        )
    };
    assert_eq!(
        before, after,
        "probe/commit must not mutate wake coordinator state"
    );
    assert_eq!(
        core.store.crew_channel_wake_state().unwrap(),
        settings_before
    );
    assert_eq!(
        core.store.list_queue(&thread_id).unwrap().len(),
        queue_before
    );
    assert_eq!(
        core.store.events_after(&thread_id, 0, 500).unwrap().len(),
        events_before
    );
    assert_eq!(
        serde_json::to_value(core.store.crew_goal(&thread_id).unwrap()).unwrap(),
        goal_before
    );
    assert_eq!(
        core.store
            .list_audit(Some(thread_id.as_str()), 200)
            .unwrap()
            .len(),
        audit_before
    );
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.counters.automatic_candidates, 1);
    assert_eq!(snapshot.counters.protected_candidates, 1);
    let debug = format!("{snapshot:?}");
    for forbidden in [
        &project_id,
        &thread_id,
        "goal-observation",
        "deliver-1",
        "Waiting for CI",
    ] {
        assert!(!debug.contains(forbidden), "snapshot leaked {forbidden}");
    }
}

#[tokio::test]
async fn project_isolation_keeps_counters_and_baselines_separate() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_a, thread_a) = add_project_thread(&core, &dir, "project-a", Vec::new()).await;
    let (project_b, thread_b) = add_project_thread(&core, &dir, "project-b", Vec::new()).await;
    let edge = WakeEdge::ReviewNotice {
        subject: "subject-iso".into(),
        notice: "review:iso:1".into(),
    };
    record(&core, &project_a, &thread_a, edge.clone());
    let a = core.wake_observation_snapshot(&project_a);
    let b = core.wake_observation_snapshot(&project_b);
    assert_eq!(a.counters.automatic_candidates, 1);
    assert_eq!(a.baselines, 1);
    assert_eq!(b.counters.automatic_candidates, 0);
    assert_eq!(b.baselines, 0);
    record(&core, &project_b, &thread_b, edge.clone());
    let b = core.wake_observation_snapshot(&project_b);
    assert_eq!(b.counters.baseline_unknown_candidates, 1);
    assert_eq!(b.baselines, 1);
    let a = core.wake_observation_snapshot(&project_a);
    assert_eq!(a.counters.automatic_candidates, 1);
    assert_eq!(a.baselines, 1);
}
