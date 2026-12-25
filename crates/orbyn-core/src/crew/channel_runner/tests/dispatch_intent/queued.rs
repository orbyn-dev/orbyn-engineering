//! Queued retransmission, `same_bot_queued` overlap and non-goal terminal state (M1 / review).

use super::*;

struct QueuedFixture {
    _dir: TempDir,
    core: Arc<Core>,
    starts: Arc<AtomicUsize>,
    release: Arc<Notify>,
    project_id: String,
    thread_id: String,
    binding: McpBinding,
    task_a: String,
    task_b: String,
}

async fn running_and_queued() -> QueuedFixture {
    let dir = TempDir::new();
    let (core, starts, release) = blocking_core(&dir).await;
    let (project_id, thread_id, binding) =
        setup(&core, &dir, vec![test_bot(BotEffort::Default)]).await;
    let first = core
        .crew_delegate_tool(
            &binding,
            &json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":"queued-key-1"}),
        )
        .await
        .unwrap();
    let task_a = first["task_id"].as_str().unwrap().to_owned();
    wait_started(&core, &thread_id, &starts).await;
    let second = core
        .crew_delegate_tool(
            &binding,
            &json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":"queued-key-2"}),
        )
        .await
        .unwrap();
    assert_eq!(second["dispatched"], true, "{second}");
    let task_b = second["task_id"].as_str().unwrap().to_owned();
    let snap = core.crew.bot_drain.snapshot(&thread_id, "builder").unwrap();
    assert_eq!(snap.active_task_id.as_deref(), Some(task_a.as_str()));
    assert_eq!(snap.queue_depth, 1, "second task must be queued");
    assert!(snap.queued_task_ids.iter().any(|id| id == &task_b));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    QueuedFixture {
        _dir: dir,
        core,
        starts,
        release,
        project_id,
        thread_id,
        binding,
        task_a,
        task_b,
    }
}

#[tokio::test]
async fn retransmission_returns_queued_prior_without_enqueueing_again() {
    let QueuedFixture {
        _dir,
        core,
        starts,
        release,
        project_id,
        thread_id,
        binding,
        task_a,
        task_b,
    } = running_and_queued().await;
    let retry = core
        .crew_delegate_tool(
            &binding,
            &json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":"queued-key-2"}),
        )
        .await
        .unwrap();
    assert_eq!(retry["dispatched"], false, "{retry}");
    assert_eq!(retry["existing"], true, "{retry}");
    assert_eq!(retry["task_id"], task_b);
    assert_eq!(retry["prior_assignment"]["task_id"], task_b);
    assert_eq!(retry["prior_assignment"]["state"], "queued", "{retry}");
    let snap = core.crew.bot_drain.snapshot(&thread_id, "builder").unwrap();
    assert_eq!(snap.active_task_id.as_deref(), Some(task_a.as_str()));
    assert_eq!(snap.queue_depth, 1, "no second enqueue");
    assert_eq!(snap.queued_task_ids, vec![task_b.clone()]);
    assert_eq!(starts.load(Ordering::SeqCst), 1, "no second start");
    assert_eq!(
        core.store.crew_dispatch_intent_count(&project_id).unwrap(),
        2
    );
    let bots = core.crew_thread_bots(&thread_id).unwrap().bots;
    assert_eq!(bots[0].active_task_id.as_deref(), Some(task_a.as_str()));
    assert_eq!(bots[0].queue_depth, 1);
    release.notify_one();
    core.runs.shutdown().await;
}

#[tokio::test]
async fn same_bot_queued_warns_and_new_key_proceeds() {
    let QueuedFixture {
        _dir,
        core,
        starts,
        release,
        project_id,
        thread_id,
        binding,
        task_a,
        task_b,
    } = running_and_queued().await;
    let third = core
        .crew_delegate_tool(
            &binding,
            &json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":"queued-key-3"}),
        )
        .await
        .unwrap();
    assert_eq!(third["dispatched"], true, "{third}");
    assert_eq!(third["existing"], false, "{third}");
    let task_c = third["task_id"].as_str().unwrap();
    assert_ne!(task_c, task_b);
    let warnings = third["overlap"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w == "same_bot_queued"),
        "new key must warn same_bot_queued: {third}"
    );
    assert!(
        warnings.iter().any(|w| w == "same_bot_active"),
        "the same bot also has an active task: {third}"
    );
    let snap = core.crew.bot_drain.snapshot(&thread_id, "builder").unwrap();
    assert_eq!(snap.active_task_id.as_deref(), Some(task_a.as_str()));
    assert_eq!(
        snap.queue_depth, 2,
        "new attempt proceeds behind queued work"
    );
    assert_eq!(snap.queued_task_ids, vec![task_b, task_c.to_owned()]);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(
        core.store.crew_dispatch_intent_count(&project_id).unwrap(),
        3
    );
    release.notify_one();
    core.runs.shutdown().await;
}

#[tokio::test]
async fn non_goal_reported_task_retransmission_reports_completed() {
    let dir = TempDir::new();
    let (core, starts, release) = blocking_core(&dir).await;
    let (_project_id, thread_id, binding) =
        setup(&core, &dir, vec![test_bot(BotEffort::Default)]).await;
    let args = json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":"completed-key-1"});
    let first = core.crew_delegate_tool(&binding, &args).await.unwrap();
    let task = first["task_id"].as_str().unwrap().to_owned();
    wait_started(&core, &thread_id, &starts).await;
    core.crew
        .channels
        .report_builder_task(&thread_id, &task, "child-reported", None)
        .expect("builder task must accept its reported state");
    let retry = core.crew_delegate_tool(&binding, &args).await.unwrap();
    assert_eq!(retry["dispatched"], false, "{retry}");
    assert_eq!(retry["existing"], true, "{retry}");
    assert_eq!(retry["task_id"], task);
    assert_eq!(retry["prior_assignment"]["state"], "completed", "{retry}");
    let snap = core.crew.bot_drain.snapshot(&thread_id, "builder").unwrap();
    assert_eq!(snap.active_task_id.as_deref(), Some(task.as_str()));
    assert_eq!(snap.queue_depth, 0, "no second enqueue");
    assert_eq!(starts.load(Ordering::SeqCst), 1, "no second start");
    release.notify_one();
    core.runs.shutdown().await;
}
