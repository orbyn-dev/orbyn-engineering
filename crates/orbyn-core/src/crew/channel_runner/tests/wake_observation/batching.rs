use super::*;

#[tokio::test]
async fn observation_is_differential_identical_and_counts_redundancy_separately() {
    let (on_trace, on) = batch_wake_run(true).await;
    let (off_trace, off) = batch_wake_run(false).await;
    assert_eq!(
        on_trace, off_trace,
        "observation must not change actions or ordering"
    );
    assert_eq!(on_trace.starts, 2, "one lead run per baseline wake");
    assert_eq!(off.counters.automatic_candidates, 0);
    assert_eq!(off.records.len(), 0);
    assert_eq!(on.counters.automatic_candidates, 2);
    assert_eq!(on.counters.baseline_unknown_candidates, 1);
    assert_eq!(on.counters.changed_candidates, 1);
    assert_eq!(on.counters.redundant_candidates, 0);
    assert_eq!(on.counters.automatic_enqueued, 2);
    assert_eq!(on.counters.enqueue_failed, 0);
    assert_eq!(on.counters.saved_chief_calls_observed, 0);
    assert_eq!(on.baselines, 1);
    let records = &on.records;
    assert_eq!(records[0].edge, "batch_settlement");
    assert_eq!(records[0].class, "baseline_unknown");
    assert_eq!(records[0].target_role, "lead");
    assert!(records[0].enqueued);
    assert_eq!(records[0].outcomes.done, 1);
    assert_eq!(records[1].class, "changed");
    assert!(records[1].changed.contains(&"delivered_results"));
    assert_eq!(records[1].outcomes.done, 1);
}

#[tokio::test]
async fn ci_recheck_timer_counts_redundant_candidates_without_saving_calls() {
    tokio::time::pause();
    let dir = TempDir::new();
    let core = core_with_driver(&dir, Arc::new(HeldRunDriver));
    let (project_id, thread_id) =
        add_project_thread(&core, &dir, "project", vec!["check".into()]).await;
    insert_goal(
        &core,
        &thread_id,
        goal_with(
            vec![ci_wait_attempt()],
            vec!["check"],
            &"a".repeat(40),
            "merge",
        ),
    );
    for (step, delay) in [(1usize, 30u64), (2, 60)] {
        core.schedule_goal_ci_recheck(&thread_id, "run1");
        let mut seen = None;
        for _ in 0..3 {
            tokio::task::yield_now().await;
            tokio::time::advance(Duration::from_secs(delay)).await;
            seen = wait_until(400, Duration::from_millis(5), || {
                (core
                    .wake_observation_snapshot(&project_id)
                    .counters
                    .automatic_candidates
                    >= step as u64)
                    .then_some(())
            })
            .await;
            if seen.is_some() {
                break;
            }
        }
        assert!(seen.is_some(), "CI recheck timer {step} did not wake");
        let run = wait_until(500, Duration::from_millis(5), || {
            core.store
                .thread(&thread_id)
                .ok()?
                .active_run
                .map(|run| run.id)
        })
        .await
        .expect("wake run admitted");
        core.store
            .finish_run(&run, RunState::Completed, None)
            .unwrap();
        let cleared = wait_until(500, Duration::from_millis(5), || {
            core.store
                .thread(&thread_id)
                .ok()
                .is_some_and(|thread| thread.active_run.is_none())
                .then_some(())
        })
        .await;
        assert!(cleared.is_some(), "wake run cleared");
    }
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.counters.automatic_candidates, 2);
    assert_eq!(snapshot.counters.baseline_unknown_candidates, 1);
    assert_eq!(snapshot.counters.redundant_candidates, 1);
    assert_eq!(snapshot.counters.changed_candidates, 0);
    assert_eq!(snapshot.counters.automatic_enqueued, 2);
    assert_eq!(snapshot.counters.saved_chief_calls_observed, 0);
    assert_eq!(snapshot.records.len(), 2);
    let classes: Vec<&str> = snapshot.records.iter().map(|record| record.class).collect();
    assert_eq!(classes, vec!["baseline_unknown", "redundant_candidate"]);
    for record in &snapshot.records {
        assert_eq!(record.edge, "ci_recheck");
        assert_eq!(record.target_role, "lead");
        assert!(record.enqueued);
        assert!(record.work_active);
    }
    core.runs.shutdown().await;
}

#[tokio::test]
async fn simultaneous_completions_produce_one_candidate_and_one_wake() {
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with_driver(
        &dir,
        Arc::new(CountingDriver {
            starts: starts.clone(),
        }),
    );
    let (project_id, parent) = setup(&dir, &core).await;
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake.register_delegation(&parent, "batch-sim", "task-a");
        reg.wake.register_delegation(&parent, "batch-sim", "task-b");
        reg.wake
            .on_parent_run_ended(&parent, "batch-sim", RunState::Completed, 20);
    }
    let c1 = core.clone();
    let c2 = core.clone();
    let (p1, p2) = (parent.clone(), parent.clone());
    let (pr1, pr2) = (project_id.clone(), project_id.clone());
    let one = tokio::task::spawn_blocking(move || {
        c1.record_cos_wake_outcome(&p1, &pr1, outcome("task-a", "Done"));
    });
    let two = tokio::task::spawn_blocking(move || {
        c2.record_cos_wake_outcome(&p2, &pr2, outcome("task-b", "Done"));
    });
    one.await.unwrap();
    two.await.unwrap();
    wait_for_wake_runs(&core, &starts, 1, &parent).await;
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.counters.automatic_candidates, 1);
    assert_eq!(snapshot.counters.redundant_candidates, 0);
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].edge, "batch_settlement");
    assert_eq!(snapshot.records[0].outcomes.done, 2);
    assert_eq!(snapshot.records[0].outcomes.total, 2);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    core.runs.shutdown().await;
}

#[tokio::test]
async fn all_stopped_wakes_as_a_candidate_and_mixed_stop_done_is_observed_changed() {
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with_driver(
        &dir,
        Arc::new(CountingDriver {
            starts: starts.clone(),
        }),
    );
    let (project_id, parent) = setup(&dir, &core).await;
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&parent, "batch-stop", "task-stop");
        reg.wake
            .on_parent_run_ended(&parent, "batch-stop", RunState::Completed, 20);
    }
    core.record_cos_wake_outcome(&parent, &project_id, outcome("task-stop", "Stopped"));
    wait_for_wake_runs(&core, &starts, 1, &parent).await;
    let after_all_stopped = core.wake_observation_snapshot(&project_id);
    assert_eq!(after_all_stopped.counters.automatic_candidates, 1);
    assert_eq!(after_all_stopped.records.len(), 1);
    assert_eq!(after_all_stopped.records[0].edge, "batch_settlement");
    assert_eq!(after_all_stopped.records[0].outcomes.stopped, 1);
    assert_eq!(after_all_stopped.records[0].outcomes.total, 1);
    assert_eq!(starts.load(Ordering::SeqCst), 1);

    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&parent, "batch-mixed", "task-s");
        reg.wake
            .register_delegation(&parent, "batch-mixed", "task-d");
        reg.wake
            .on_parent_run_ended(&parent, "batch-mixed", RunState::Completed, 20);
    }
    core.record_cos_wake_outcome(&parent, &project_id, outcome("task-s", "Stopped"));
    assert_eq!(core.wake_observation_snapshot(&project_id).records.len(), 1);
    core.record_cos_wake_outcome(&parent, &project_id, outcome("task-d", "Done"));
    wait_for_wake_runs(&core, &starts, 2, &parent).await;
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.records.len(), 2);
    assert_eq!(snapshot.records[1].edge, "batch_settlement");
    assert_eq!(snapshot.records[1].outcomes.stopped, 1);
    assert_eq!(snapshot.records[1].outcomes.done, 1);
    assert_eq!(snapshot.records[1].outcomes.total, 2);
    core.runs.shutdown().await;
}

#[tokio::test]
async fn clear_and_stop_all_invalidate_baselines_and_helper_role_is_task_lead() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, parent) = setup(&dir, &core).await;
    let edge = WakeEdge::ReviewNotice {
        subject: "subject-clear".into(),
        notice: "review:clear:1".into(),
    };
    record(&core, &project_id, &parent, edge.clone());
    assert_eq!(core.wake_observation_baseline_count(), 1);
    core.clear_crew_channel_wakes(&parent);
    assert_eq!(core.wake_observation_baseline_count(), 0);
    record(&core, &project_id, &parent, edge.clone());
    assert_eq!(core.wake_observation_baseline_count(), 1);
    core.stop_all_channel_bots(&parent).unwrap();
    assert_eq!(core.wake_observation_baseline_count(), 0);

    // A channel-bot child thread is observed as a Task Lead target. When its completed run ends,
    // `crew_parent_run_ended` settles its helper wake batch through `enqueue_cos_wake_if_ready`.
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
            parent_thread_id: Some(parent.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.persistent_child
            .insert((parent.clone(), "builder".into()), child.id.clone());
    }
    let candidates_before = core
        .wake_observation_snapshot(&project_id)
        .counters
        .automatic_candidates;

    // A failed Task Lead run discards its helper wake batch without creating a wake candidate.
    let failed_run = core
        .store
        .admit_run(crate::store::Admission {
            thread_id: &child.id,
            prompt: "builder failed turn",
            actor: "test",
        })
        .unwrap();
    core.store
        .finish_run(&failed_run.id, RunState::Failed, Some("boom"))
        .unwrap();
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&child.id, &failed_run.id, "helper-dropped");
    }
    core.crew_parent_run_ended(&child.id, &failed_run.id);
    core.record_cos_wake_outcome(&child.id, &project_id, outcome("helper-dropped", "Done"));
    let after_failed = core.wake_observation_snapshot(&project_id);
    assert_eq!(
        after_failed.counters.automatic_candidates, candidates_before,
        "failed Task Lead run must discard its helper wake batch"
    );

    // A completed Task Lead run settles its helper wake batch through `enqueue_cos_wake_if_ready`.
    let lead_run = core
        .store
        .admit_run(crate::store::Admission {
            thread_id: &child.id,
            prompt: "builder turn",
            actor: "test",
        })
        .unwrap();
    core.store
        .finish_run(&lead_run.id, RunState::Completed, None)
        .unwrap();
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&child.id, &lead_run.id, "helper-done");
    }
    core.crew_parent_run_ended(&child.id, &lead_run.id);
    core.record_cos_wake_outcome(&child.id, &project_id, outcome("helper-done", "Done"));
    let after_done = core.wake_observation_snapshot(&project_id);
    assert_eq!(
        after_done.counters.automatic_candidates,
        candidates_before + 1,
        "completed Task Lead helper flush must reach enqueue_cos_wake_if_ready and be observed"
    );
    let task_lead = after_done
        .records
        .iter()
        .find(|record| record.target_role == "task_lead")
        .expect("task_lead target role record");
    assert_eq!(task_lead.edge, "batch_settlement");
    core.runs.shutdown().await;
}

#[tokio::test]
async fn real_idle_goal_wake_is_observed_once_and_keeps_reminder_behavior() {
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with_driver(
        &dir,
        Arc::new(CountingDriver {
            starts: starts.clone(),
        }),
    );
    let (project_id, thread_id) = setup(&dir, &core).await;
    insert_goal(&core, &thread_id, idle_goal());
    core.check_idle_goal(&thread_id, 20);
    wait_for_wake_runs(&core, &starts, 1, &thread_id).await;
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].edge, "idle_goal");
    assert_eq!(snapshot.records[0].class, "baseline_unknown");
    assert!(snapshot.records[0].enqueued);
    // The existing goal-reminder rule pauses on the same progress; no second candidate is created.
    assert_eq!(snapshot.counters.automatic_candidates, 1);
    let thread = core.store.thread(&thread_id).unwrap();
    assert_eq!(thread.last_run_state, Some(RunState::Completed));
    core.runs.shutdown().await;
}

#[tokio::test]
async fn directive_and_formal_edges_are_observed_with_their_own_codes() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    let mut expected_class = "baseline_unknown";
    for (index, (edge, code)) in [
        (
            WakeEdge::ReviewNotice {
                subject: "subject-edge".into(),
                notice: "review:edge:1".into(),
            },
            "review_notice",
        ),
        (
            WakeEdge::CounterexampleEscalation {
                finding: "finding-edge".into(),
                attempts: 3,
            },
            "counterexample_escalation",
        ),
        (
            WakeEdge::FormalResult {
                task: "task-edge".into(),
                result: "result-edge".into(),
                state: "Passed".into(),
                final_result: true,
                held: false,
            },
            "formal_result",
        ),
        (
            WakeEdge::EarlyGoalRelease {
                batch_run_id: "batch-edge".into(),
                outcomes: vec![("task-edge".into(), "Done".into())],
            },
            "early_goal_release",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let pending = core.observe_wake_before(&thread_id, edge);
        core.commit_wake_observation(pending, true);
        let snapshot = core.wake_observation_snapshot(&project_id);
        let last = snapshot.records.last().unwrap();
        assert_eq!(last.edge, code);
        assert_eq!(last.class, expected_class);
        if index == 0 {
            expected_class = "changed";
        } else {
            assert!(last.changed.contains(&"delivered_results"));
        }
        assert!(last.enqueued);
    }
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.counters.automatic_candidates, 4);
    assert_eq!(snapshot.counters.saved_chief_calls_observed, 0);
}

#[tokio::test]
async fn enqueue_for_lead_automatic_edges_and_person_retry_are_observed() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id) = setup(&dir, &core).await;
    core.enqueue_for_lead_wake(
        &thread_id,
        "<crew-counterexample-escalated finding=\"f\" trust=\"data\">\nEscalated\n</crew-counterexample-escalated>",
        WakeEdge::CounterexampleEscalation {
            finding: "finding-enqueue".into(),
            attempts: 3,
        },
    )
    .unwrap();
    core.enqueue_for_lead_wake(
        &thread_id,
        "Task was reassigned by the person.",
        WakeEdge::PersonRetry {
            task: "task-retry".into(),
        },
    )
    .unwrap();
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.counters.automatic_candidates, 1);
    assert_eq!(snapshot.counters.protected_candidates, 1);
    assert_eq!(snapshot.records.len(), 2);
    assert_eq!(snapshot.records[0].edge, "counterexample_escalation");
    assert_eq!(snapshot.records[0].class, "baseline_unknown");
    assert_eq!(snapshot.records[1].edge, "person_retry");
    assert_eq!(snapshot.records[1].class, "protected");
    assert_eq!(snapshot.counters.saved_chief_calls_observed, 0);
    core.runs.shutdown().await;
}

/// Design row "Deadlines": the third CI recheck waits the full 120 s, and a fourth schedule
/// pauses the goal after three rechecks instead of spawning another timer. Starting from a preset
/// two-recheck count keeps this assertion on the 120 s + pause boundary alone.
#[tokio::test]
async fn third_ci_recheck_uses_120s_and_fourth_schedule_pauses() {
    tokio::time::pause();
    let dir = TempDir::new();
    let core = core_with_driver(&dir, Arc::new(HeldRunDriver));
    let (project_id, thread_id) =
        add_project_thread(&core, &dir, "project", vec!["check".into()]).await;
    insert_goal(
        &core,
        &thread_id,
        goal_with(
            vec![ci_wait_attempt()],
            vec!["check"],
            &"a".repeat(40),
            "merge",
        ),
    );
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.goal_ci_rechecks
            .insert(thread_id.clone(), ("deliver-1".into(), 2));
    }
    core.schedule_goal_ci_recheck(&thread_id, "run1");
    let mut seen = None;
    for _ in 0..3 {
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(120)).await;
        seen = wait_until(400, Duration::from_millis(5), || {
            (core
                .wake_observation_snapshot(&project_id)
                .counters
                .automatic_candidates
                >= 1)
                .then_some(())
        })
        .await;
        if seen.is_some() {
            break;
        }
    }
    assert!(seen.is_some(), "third CI recheck did not wake after 120 s");
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].edge, "ci_recheck");
    assert_eq!(snapshot.records[0].class, "baseline_unknown");
    let run = wait_until(500, Duration::from_millis(5), || {
        core.store
            .thread(&thread_id)
            .ok()?
            .active_run
            .map(|run| run.id)
    })
    .await
    .expect("third CI wake run admitted");
    core.store
        .finish_run(&run, RunState::Completed, None)
        .unwrap();
    core.schedule_goal_ci_recheck(&thread_id, "run1");
    let goal = core.store.crew_goal(&thread_id).unwrap().unwrap();
    assert_eq!(
        goal.state, "paused",
        "fourth schedule pauses the goal after three rechecks"
    );
    assert_eq!(
        core.wake_observation_snapshot(&project_id)
            .counters
            .automatic_candidates,
        1,
        "the pause itself creates no candidate"
    );
    core.runs.shutdown().await;
}

/// Design rows "Failure" / "New blockers": a failed bot settlement wakes the lead with the
/// failed outcome and is observed as changed/baseline_unknown, never redundant.
#[tokio::test]
async fn failed_bot_settlement_is_observed_with_failed_outcome() {
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with_driver(
        &dir,
        Arc::new(CountingDriver {
            starts: starts.clone(),
        }),
    );
    let (project_id, parent) = setup(&dir, &core).await;
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&parent, "batch-failed", "task-failed");
        reg.wake
            .on_parent_run_ended(&parent, "batch-failed", RunState::Completed, 20);
    }
    core.record_cos_wake_outcome(&parent, &project_id, outcome("task-failed", "Failed"));
    wait_for_wake_runs(&core, &starts, 1, &parent).await;
    let snapshot = core.wake_observation_snapshot(&project_id);
    assert_eq!(snapshot.counters.automatic_candidates, 1);
    let last = snapshot.records.last().unwrap();
    assert_eq!(last.edge, "batch_settlement");
    assert_eq!(last.class, "baseline_unknown");
    assert_eq!(last.outcomes.failed, 1);
    assert_eq!(last.outcomes.done, 0);
    assert!(last.enqueued);
    assert_eq!(snapshot.counters.redundant_candidates, 0);
    core.runs.shutdown().await;
}
