use super::*;

#[tokio::test]
async fn text_only_lead_turn_gets_one_corrective_wake_then_blocker_pause_without_loop() {
    let dir = TempDir::new();
    let w = world(dir, None).await;
    let goal_id = seed(&w, patch_plan(), None);
    assert!(
        w.core
            .store
            .control_crew_goal(&w.thread_id, &goal_id, "complete", Some("done"))
            .is_err(),
        "a text summary cannot complete an unmet goal"
    );

    w.core.check_idle_goal(&w.thread_id, cap(&w));
    let paused = wait_goal(&w, |goal| goal.state == "paused").await;
    let summary = paused.summary.clone().unwrap_or_default();
    assert!(
        summary.contains("after one corrective planning turn"),
        "{summary}"
    );
    assert!(
        summary.contains("advance=ready; ready=[dates]"),
        "{summary}"
    );
    assert!(
        summary.contains("no_progress_after_corrective_turn"),
        "{summary}"
    );
    assert_eq!(
        paused.attempts.len(),
        0,
        "no task or attempt may be fabricated"
    );
    assert_eq!(
        w.driver.starts.load(Ordering::SeqCst),
        1,
        "exactly one corrective lead turn"
    );
    let prompts = w.driver.prompts.lock().unwrap().clone();
    assert_eq!(prompts.len(), 1);
    assert!(
        prompts[0].contains("<crew-goal-wake id=\""),
        "{}",
        prompts[0]
    );
    assert!(
        prompts[0].contains("advance=ready; ready=[dates]"),
        "{}",
        prompts[0]
    );
    assert!(
        prompts[0].contains("text-only reply does not complete or advance the goal"),
        "{}",
        prompts[0]
    );
    // No second wake, reminder or lead run after the blocker pause.
    wait_until(20, Duration::from_millis(10), || {
        (w.driver.starts.load(Ordering::SeqCst) > 1).then_some(())
    })
    .await;
    w.core.check_idle_goal(&w.thread_id, cap(&w));
    let after = goal(&w);
    assert_eq!(after.state, "paused");
    assert_eq!(after.attempts.len(), 0);
    assert_eq!(w.driver.starts.load(Ordering::SeqCst), 1);
    assert!(w.core.store.list_queue(&w.thread_id).unwrap().is_empty());
    w.core.runs.shutdown().await;
}

#[tokio::test]
async fn failed_retry_without_new_progress_gets_the_blocker_pause_not_a_second_reminder() {
    let dir = TempDir::new();
    let gate = Arc::new(Notify::new());
    let w = world(dir, Some(gate.clone())).await;
    let goal_id = seed(&w, patch_plan(), None);
    w.core.check_idle_goal(&w.thread_id, cap(&w));
    wait_until(300, Duration::from_millis(10), || {
        (w.driver.starts.load(Ordering::SeqCst) == 1
            && w.core
                .store
                .thread(&w.thread_id)
                .unwrap()
                .active_run
                .is_some())
        .then_some(())
    })
    .await
    .expect("held corrective lead run");

    // The corrective planning turn admits one retry that fails without a new pass.
    claim(&w, &goal_id, "dates", "task-retry");
    mark(&w, "task-retry", "running", None);
    mark(&w, "task-retry", "failed", Some("still broken"));
    gate.notify_one();

    let paused = wait_goal(&w, |goal| goal.state == "paused").await;
    assert_eq!(paused.attempts.len(), 1, "only the one failed retry exists");
    let summary = paused.summary.clone().unwrap_or_default();
    assert!(
        summary.contains("after one corrective planning turn"),
        "{summary}"
    );
    assert!(
        summary.contains("advance=ready; ready=[dates]; failed=[dates]"),
        "the blocker must name the failed step; got {summary}"
    );
    assert!(
        summary.contains("no_progress_after_corrective_turn"),
        "{summary}"
    );
    assert_eq!(
        w.driver.starts.load(Ordering::SeqCst),
        1,
        "a failed retry must not arm a second corrective reminder"
    );
    wait_until(20, Duration::from_millis(10), || {
        (w.driver.starts.load(Ordering::SeqCst) > 1).then_some(())
    })
    .await;
    assert_eq!(w.driver.starts.load(Ordering::SeqCst), 1);
    assert!(w.core.store.list_queue(&w.thread_id).unwrap().is_empty());
    w.core.runs.shutdown().await;
}

#[tokio::test]
async fn action_ask_is_an_explicit_incomplete_outcome_and_stops_idle_reminders() {
    let dir = TempDir::new();
    let w = world(dir, None).await;
    let goal_id = seed(&w, patch_plan(), None);
    let run = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &w.thread_id,
            prompt: "Run as a Crew goal",
            actor: "person:crew_goal",
        })
        .unwrap();
    let ask = w
        .core
        .crew_delegate_tool(
            &binding(&w, run.id.clone()),
            &json!({
                "action": "ask",
                "goal_id": goal_id,
                "summary": "A person must decide the date boundary."
            }),
        )
        .await
        .unwrap();
    assert_eq!(ask["goal"]["state"], "paused");
    let paused = goal(&w);
    assert_eq!(paused.state, "paused");
    assert_eq!(
        paused.summary.as_deref(),
        Some("A person must decide the date boundary.")
    );
    w.core
        .store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();

    w.core.check_idle_goal(&w.thread_id, cap(&w));
    let after = goal(&w);
    assert_eq!(after.state, "paused", "action=ask stays accepted");
    assert_eq!(after.attempts.len(), 0);
    assert_eq!(
        w.driver.starts.load(Ordering::SeqCst),
        0,
        "no idle wake after an explicit incomplete outcome"
    );
    assert!(w.core.store.list_queue(&w.thread_id).unwrap().is_empty());
    w.core.runs.shutdown().await;
}

#[tokio::test]
async fn human_pause_is_accepted_and_the_wake_ceiling_still_caps_a_corrective_reminder() {
    let dir = TempDir::new();
    let w = world(dir, None).await;
    let goal_id = seed(&w, patch_plan(), None);
    let paused = w
        .core
        .crew_control_goal(&w.thread_id, &goal_id, "pause")
        .await
        .unwrap();
    assert_eq!(paused.state, "paused");
    w.core.check_idle_goal(&w.thread_id, cap(&w));
    assert_eq!(goal(&w).state, "paused");
    assert_eq!(w.driver.starts.load(Ordering::SeqCst), 0);
    assert!(w.core.store.list_queue(&w.thread_id).unwrap().is_empty());
    w.core.runs.shutdown().await;

    // A goal reminder already using the ceiling is not sent a second automatic wake.
    let dir = TempDir::new();
    let w = world(dir, None).await;
    seed(&w, patch_plan(), None);
    let mut profile = test_profile(&w.project_id, test_bot(BotEffort::Default));
    profile.chief_wake_ceiling = Some(1);
    w.core
        .crew_save_project_profile(&w.project_id, profile)
        .await
        .unwrap();
    let ceiling = cap(&w);
    assert_eq!(ceiling, 1);
    {
        let mut reg = w.core.crew.channel_runs.lock().unwrap();
        assert!(reg.wake.reserve_goal_wake(&w.thread_id, ceiling));
    }
    w.core.check_idle_goal(&w.thread_id, ceiling);
    let paused = wait_goal(&w, |goal| goal.state == "paused").await;
    let summary = paused.summary.clone().unwrap_or_default();
    assert!(summary.contains("wake_ceiling_reached"), "{summary}");
    assert_eq!(w.driver.starts.load(Ordering::SeqCst), 0);
    assert!(w.core.store.list_queue(&w.thread_id).unwrap().is_empty());
    assert_eq!(paused.attempts.len(), 0);
    w.core.runs.shutdown().await;
}
