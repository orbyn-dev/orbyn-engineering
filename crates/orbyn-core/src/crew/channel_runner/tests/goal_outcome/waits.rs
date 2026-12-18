use super::*;

fn seed_ci_wait(w: &World) -> String {
    let goal_id = seed(
        w,
        pr_plan(),
        Some("https://github.com/acme/repo#main".into()),
    );
    pass_work(w, &goal_id);
    pass_gate(w, &goal_id, "verify", "task-c");
    pass_gate(w, &goal_id, "review", "task-r");
    claim_chief(w, &goal_id, "deliver", "task-d");
    mark(w, "task-d", "running", Some("Checking authorized delivery"));
    w.core
        .store
        .swap_goal_delivery_wait(
            &w.thread_id,
            &goal_id,
            "task-d",
            "Checking authorized delivery",
            "Waiting for CI digest-run-1 Pending",
        )
        .unwrap();
    goal_id
}

fn schedule_recheck(w: &World, task: &str) {
    let mut reg = w.core.crew.channel_runs.lock().unwrap();
    reg.goal_ci_rechecks
        .insert(w.thread_id.clone(), (task.into(), 1));
}

#[tokio::test]
async fn newly_admitted_task_with_current_prerequisites_is_a_valid_wait() {
    let dir = TempDir::new();
    let w = world(dir, None).await;
    let goal_id = seed(&w, patch_plan(), None);
    pass_work(&w, &goal_id);
    claim(&w, &goal_id, "verify", "task-verify");
    mark(&w, "task-verify", "running", Some("running"));
    let before = goal(&w);

    w.core.check_idle_goal(&w.thread_id, cap(&w));
    let after = goal(&w);
    assert_eq!(after.state, "active", "a valid wait must not be paused");
    assert_eq!(
        after.attempts.len(),
        before.attempts.len(),
        "no fabricated task"
    );
    assert_eq!(
        w.driver.starts.load(Ordering::SeqCst),
        0,
        "no idle wake while a valid worker wait exists"
    );
    assert!(w.core.store.list_queue(&w.thread_id).unwrap().is_empty());
    w.core.runs.shutdown().await;
}

#[tokio::test]
async fn ci_delivery_wait_needs_its_scheduled_recheck_and_is_not_a_stale_wait() {
    // Without a scheduled recheck there is no wake condition: pause with a blocker, no wake.
    let dir = TempDir::new();
    let w = world(dir, None).await;
    seed_ci_wait(&w);
    let before = goal(&w).attempts.len();
    w.core.check_idle_goal(&w.thread_id, cap(&w));
    let paused = wait_goal(&w, |goal| goal.state == "paused").await;
    let summary = paused.summary.clone().unwrap_or_default();
    assert!(
        summary.contains("waiting for CI without a scheduled recheck"),
        "{summary}"
    );
    assert!(
        summary.contains("advance=delivery_waiting; step=deliver"),
        "{summary}"
    );
    assert_eq!(w.driver.starts.load(Ordering::SeqCst), 0);
    assert_eq!(paused.attempts.len(), before);
    w.core.runs.shutdown().await;

    // With the bounded recheck scheduled, the same wait is accepted.
    let dir = TempDir::new();
    let w = world(dir, None).await;
    let goal_id = seed_ci_wait(&w);
    schedule_recheck(&w, "task-d");
    w.core.check_idle_goal(&w.thread_id, cap(&w));
    assert_eq!(goal(&w).state, "active", "a scheduled CI wait is valid");
    assert_eq!(w.driver.starts.load(Ordering::SeqCst), 0);
    assert!(w.core.store.list_queue(&w.thread_id).unwrap().is_empty());

    // A malformed marker without the two-part run, even with a stale timer entry, is rejected.
    w.core
        .store
        .swap_goal_delivery_wait(
            &w.thread_id,
            &goal_id,
            "task-d",
            "Waiting for CI digest-run-1 Pending",
            "Waiting for CI pending",
        )
        .unwrap();
    w.core.check_idle_goal(&w.thread_id, cap(&w));
    let paused = wait_goal(&w, |goal| goal.state == "paused").await;
    let summary = paused.summary.clone().unwrap_or_default();
    assert!(
        summary.contains("waiting for CI without a scheduled recheck"),
        "{summary}"
    );
    assert!(summary.contains("missing_wake_condition"), "{summary}");
    assert_eq!(w.driver.starts.load(Ordering::SeqCst), 0);
    w.core.runs.shutdown().await;
}

#[tokio::test]
async fn in_flight_lead_run_and_pending_batch_do_not_fire_terminal_pauses() {
    // An active lead run returns before the terminal missing-wake pause.
    let dir = TempDir::new();
    let w = world(dir, None).await;
    seed_ci_wait(&w);
    let held = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &w.thread_id,
            prompt: "held lead turn",
            actor: "test",
        })
        .unwrap();
    w.core.check_idle_goal(&w.thread_id, cap(&w));
    assert_eq!(
        goal(&w).state,
        "active",
        "no terminal pause while a lead run is in flight"
    );
    assert_eq!(w.driver.starts.load(Ordering::SeqCst), 0);
    assert!(w.core.store.list_queue(&w.thread_id).unwrap().is_empty());
    w.core
        .store
        .finish_run(&held.id, RunState::Completed, None)
        .unwrap();
    w.core.check_idle_goal(&w.thread_id, cap(&w));
    let paused = wait_goal(&w, |goal| goal.state == "paused").await;
    assert!(
        paused
            .summary
            .unwrap_or_default()
            .contains("missing_wake_condition")
    );
    w.core.runs.shutdown().await;

    // A pending wake batch also returns before the terminal pause, then pauses once cleared.
    let dir = TempDir::new();
    let w = world(dir, None).await;
    seed_ci_wait(&w);
    {
        let mut reg = w.core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&w.thread_id, "run-batch", "task-batch");
    }
    w.core.check_idle_goal(&w.thread_id, cap(&w));
    assert_eq!(
        goal(&w).state,
        "active",
        "no terminal pause while a wake batch is pending"
    );
    assert_eq!(w.driver.starts.load(Ordering::SeqCst), 0);
    {
        let mut reg = w.core.crew.channel_runs.lock().unwrap();
        reg.wake.clear_thread(&w.thread_id);
    }
    w.core.check_idle_goal(&w.thread_id, cap(&w));
    let paused = wait_goal(&w, |goal| goal.state == "paused").await;
    assert!(
        paused
            .summary
            .unwrap_or_default()
            .contains("missing_wake_condition")
    );
    w.core.runs.shutdown().await;
}
