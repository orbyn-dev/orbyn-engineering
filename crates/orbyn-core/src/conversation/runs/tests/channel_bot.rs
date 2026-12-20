use super::*;

#[tokio::test]
async fn channel_bot_auto_approved_permissions_never_enter_waiting_approval() {
    use crate::crew::channel_runner::ActiveChannelBotRun;
    use orbyn_contracts::{
        BotQueueItem, BotSessionState, CrewBotRole, DelegatedTaskState, DelegationOrigin,
    };

    let saw_permission_reply = Arc::new(AtomicBool::new(false));
    let saw_cb = saw_permission_reply.clone();
    let hold_open = Arc::new(tokio::sync::Notify::new());
    let hold_cb = hold_open.clone();
    let allowed_gate = Arc::new(tokio::sync::Notify::new());
    let allowed_cb = allowed_gate.clone();

    let script: Script = Arc::new(move |_spec: RunSpec, events, _| {
        let saw_cb = saw_cb.clone();
        let hold_cb = hold_cb.clone();
        let allowed_cb = allowed_cb.clone();
        tokio::spawn(async move {
            let verdict = ask(
                &events,
                ActionKind::Command,
                "pwd && ls -la".into(),
                "Run pwd && ls -la".into(),
                json!({ "command": "pwd && ls -la" }),
            )
            .await;
            assert!(verdict.is_allowed(), "expected auto-allow, got {verdict:?}");
            saw_cb.store(true, Ordering::SeqCst);
            allowed_cb.notify_one();
            // Stay running for a moment with no ToolCallStart/TextMessageContent so any bogus
            // WaitingApproval transition would remain observable.
            hold_cb.notified().await;
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });

    for (label, mode) in [
        ("full_access", PermissionMode::FullAccess),
        ("supervised_autopilot", PermissionMode::Supervised),
    ] {
        saw_permission_reply.store(false, Ordering::SeqCst);
        let dir = TempDir::new();
        let root = crate::testing::library(&dir.path().join("library"));
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.crew_preview = true;
        let core = Arc::new(Core::open(config).unwrap());
        core.runs.ensure_crew_bound(&core);
        core.gate
            .bind_review(Arc::new(crate::crew::GateReview(Arc::downgrade(&core))));
        core.engines.register(Arc::new(ScriptDriver {
            id: "script".into(),
            family: "script".into(),
            script: script.clone(),
            capabilities: capabilities(),
            warms: false,
            update_script: "echo updated".into(),
            probes: Default::default(),
            start_failure: None,
            steer_log: None,
        }));
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        let project = core.new_project("project", false, None).await.unwrap();
        core.store.trust_project(&project.id, "t").unwrap();
        let bot_thread = core
            .create_thread(CreateThread {
                project_id: Some(project.id.clone()),
                engine: "script".into(),
                model: None,
                title: Some("Crew @review".into()),
                worktree: None,
                skill_profile: None,
                base_branch: None,
                effort: None,
                options: std::collections::BTreeMap::new(),
                branch_name_seed: None,
            })
            .await
            .unwrap();
        core.store
            .update_thread(
                &bot_thread.id,
                &orbyn_contracts::UpdateThread {
                    permission_mode: Some(mode),
                    ..Default::default()
                },
                "t",
            )
            .unwrap();

        let parent_id = "parent-1".to_owned();
        let bot_id = "review".to_owned();
        core.crew
            .bot_drain
            .enqueue(BotQueueItem {
                task_id: "task-1".into(),
                thread_id: parent_id.clone(),
                project_id: project.id.clone(),
                bot_id: bot_id.clone(),
                prompt: "review".into(),
                cursor: 1,
                owned_paths: Vec::new(),
                worktree_path: None,
                is_writer: false,
                depth: 0,
                origin: DelegationOrigin::Human,
                batch_run_id: None,
                provider: None,
                model: None,
                effort: None,
                enqueued_at: "2026-12-11T00:00:00Z".into(),
            })
            .unwrap();
        core.crew
            .bot_drain
            .try_acquire(&parent_id, &bot_id, 2)
            .unwrap();
        let exec = core
            .crew
            .bot_drain
            .grant_execution(&parent_id, &bot_id)
            .unwrap();
        {
            let mut reg = core.crew.channel_runs.lock().unwrap();
            reg.persistent_child
                .insert((parent_id.clone(), bot_id.clone()), bot_thread.id.clone());
            reg.active_by_child.insert(
                bot_thread.id.clone(),
                ActiveChannelBotRun {
                    parent_thread_id: parent_id.clone(),
                    project_id: project.id.clone(),
                    bot_id: bot_id.clone(),
                    bot_name: "Reviewer".into(),
                    role: CrewBotRole::Reviewer,
                    worktree_isolated: false,
                    task_id: "task-1".into(),
                    depth: 0,
                    origin: DelegationOrigin::Human,
                    batch_run_id: None,
                    caller_thread_id: None,
                    worktree: None,
                    owned_paths: Vec::new(),
                    engine: "claude".into(),
                    reports_subagents: true,
                    native_subagents: Default::default(),
                    waiting_approval: false,
                    turn_budget: 20,
                    execution_policy: Default::default(),
                    turns_used: 0,
                    step_count: 0,
                    turn_budget_hit: false,
                },
            );
        }
        core.crew.channels.sync_bot_executing(
            &parent_id,
            &bot_id,
            &exec,
            &bot_thread.id,
            None,
            Vec::new(),
            None,
        );
        let mut channel_rx = core.crew.channels.subscribe();

        let run = core.runs.admit(&bot_thread.id, "inspect", "t").unwrap();
        await_signal(
            &format!("{label}: the gate's auto-approve verdict"),
            &allowed_gate,
        )
        .await;

        let drain_snap = core.crew.bot_drain.snapshot(&parent_id, &bot_id).unwrap();
        assert_eq!(
            drain_snap.state,
            BotSessionState::Executing,
            "{label}: bot must remain Executing"
        );
        assert_eq!(
            drain_snap.active_task_state,
            Some(DelegatedTaskState::Running),
            "{label}: auto-approved permission must never enter WaitingApproval"
        );
        assert!(
            !core
                .crew
                .channel_runs
                .lock()
                .unwrap()
                .active_by_child
                .get(&bot_thread.id)
                .unwrap()
                .waiting_approval,
            "{label}: waiting_approval flag must stay false"
        );
        while let Ok(evt) = channel_rx.try_recv() {
            for bot in evt.bots {
                assert_ne!(
                    bot.status_label, "Waiting on approval",
                    "{label}: SSE must never pulse Waiting on approval for auto-approved actions"
                );
            }
        }

        hold_open.notify_one();
        assert_eq!(until_terminal(&core, &run.id).await, RunState::Completed);
        assert!(saw_permission_reply.load(Ordering::SeqCst));
        core.runs.shutdown().await;
    }
}

#[tokio::test]
async fn channel_bot_held_human_approval_and_question_enter_and_exit_waiting_approval() {
    use crate::crew::channel_runner::ActiveChannelBotRun;
    use orbyn_contracts::{
        BotQueueItem, BotSessionState, CrewBotRole, DelegatedTaskState, DelegationOrigin, Question,
    };
    use std::collections::BTreeMap;

    let hold_after_approval = Arc::new(tokio::sync::Notify::new());
    let hold_approval_cb = hold_after_approval.clone();
    let approval_resolved = Arc::new(tokio::sync::Notify::new());
    let approval_resolved_cb = approval_resolved.clone();
    let hold_after_question = Arc::new(tokio::sync::Notify::new());
    let hold_question_cb = hold_after_question.clone();
    let question_resolved = Arc::new(tokio::sync::Notify::new());
    let question_resolved_cb = question_resolved.clone();

    let script: Script = Arc::new(move |_spec: RunSpec, events, _| {
        let hold_approval_cb = hold_approval_cb.clone();
        let approval_resolved_cb = approval_resolved_cb.clone();
        let hold_question_cb = hold_question_cb.clone();
        let question_resolved_cb = question_resolved_cb.clone();
        tokio::spawn(async move {
            // 1. Unsafe command in Supervised mode queues a real human approval.
            let verdict = ask(
                &events,
                ActionKind::Command,
                "rm -rf tmp".into(),
                "Run rm -rf tmp".into(),
                json!({ "command": "rm -rf tmp" }),
            )
            .await;
            assert!(verdict.is_allowed());
            approval_resolved_cb.notify_one();
            hold_approval_cb.notified().await;

            // 2. EngineEvent::Question opens a real pending human question.
            let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
            let _ = events
                .send(EngineEvent::Question(crate::agents::driver::QuestionAsk {
                    questions: vec![Question {
                        id: "q1".into(),
                        header: "Confirm".into(),
                        question: "Proceed?".into(),
                        options: Vec::new(),
                        multi_select: false,
                        allow_other: false,
                        secret: false,
                    }],
                    reply: reply_tx,
                    cancel: None,
                }))
                .await;
            let answers = reply_rx.await.unwrap();
            assert!(answers.is_some());
            question_resolved_cb.notify_one();
            hold_question_cb.notified().await;

            let _ = events.send(text("all done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });

    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.crew_preview = true;
    let core = Arc::new(Core::open(config).unwrap());
    core.runs.ensure_crew_bound(&core);
    core.gate
        .bind_review(Arc::new(crate::crew::GateReview(Arc::downgrade(&core))));
    core.engines.register(Arc::new(ScriptDriver {
        id: "script".into(),
        family: "script".into(),
        script,
        capabilities: capabilities(),
        warms: false,
        update_script: "echo updated".into(),
        probes: Default::default(),
        start_failure: None,
        steer_log: None,
    }));
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("project", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let bot_thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id.clone()),
            engine: "script".into(),
            model: None,
            title: Some("Crew @build".into()),
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: std::collections::BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap();
    core.store
        .update_thread(
            &bot_thread.id,
            &orbyn_contracts::UpdateThread {
                permission_mode: Some(PermissionMode::Supervised),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    let parent_id = "parent-human-wait".to_owned();
    let bot_id = "build".to_owned();
    core.crew
        .bot_drain
        .enqueue(BotQueueItem {
            task_id: "task-1".into(),
            thread_id: parent_id.clone(),
            project_id: project.id.clone(),
            bot_id: bot_id.clone(),
            prompt: "work".into(),
            cursor: 1,
            owned_paths: Vec::new(),
            worktree_path: None,
            is_writer: true,
            depth: 0,
            origin: DelegationOrigin::Human,
            batch_run_id: None,
            provider: None,
            model: None,
            effort: None,
            enqueued_at: "2026-12-11T00:00:00Z".into(),
        })
        .unwrap();
    core.crew
        .bot_drain
        .try_acquire(&parent_id, &bot_id, 2)
        .unwrap();
    let exec = core
        .crew
        .bot_drain
        .grant_execution(&parent_id, &bot_id)
        .unwrap();
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.persistent_child
            .insert((parent_id.clone(), bot_id.clone()), bot_thread.id.clone());
        reg.active_by_child.insert(
            bot_thread.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: parent_id.clone(),
                project_id: project.id.clone(),
                bot_id: bot_id.clone(),
                bot_name: "Builder".into(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: "task-1".into(),
                depth: 0,
                origin: DelegationOrigin::Human,
                batch_run_id: None,
                caller_thread_id: None,
                worktree: None,
                owned_paths: Vec::new(),
                engine: "claude".into(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 0,
                step_count: 0,
                turn_budget_hit: false,
            },
        );
    }
    core.crew.channels.sync_bot_executing(
        &parent_id,
        &bot_id,
        &exec,
        &bot_thread.id,
        None,
        Vec::new(),
        None,
    );

    let run = core.runs.admit(&bot_thread.id, "run work", "t").unwrap();

    // 1. Wait until the human approval row exists and observe WaitingApproval.
    let approval_id = poll_until(HANG_GUARD, || {
        core.store
            .pending_for_thread(&bot_thread.id)
            .unwrap()
            .pop()
            .map(|pending| pending.id)
    })
    .await
    .expect("approval row never appeared");
    poll_until(HANG_GUARD, || {
        (core
            .crew
            .bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state
            == Some(DelegatedTaskState::WaitingApproval))
        .then_some(())
    })
    .await;
    assert_eq!(
        core.crew
            .bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state,
        Some(DelegatedTaskState::WaitingApproval)
    );

    // Decide the approval -> bot immediately exits WaitingApproval without needing any new AG-UI event.
    core.gate
        .decide(&approval_id, true, false, "person")
        .unwrap();
    await_signal(
        "the approval verdict reaching the script",
        &approval_resolved,
    )
    .await;
    assert_eq!(
        core.crew
            .bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state,
        Some(DelegatedTaskState::Running)
    );
    assert_eq!(
        core.crew
            .bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .state,
        BotSessionState::Executing
    );

    // 2. Release script to ask a human question -> enters WaitingApproval, then exits on answer.
    hold_after_approval.notify_one();
    let question_id = poll_until(HANG_GUARD, || {
        core.store
            .list_questions(
                Some(&bot_thread.id),
                Some(orbyn_contracts::QuestionState::Pending),
            )
            .unwrap()
            .pop()
            .map(|pending| pending.id)
    })
    .await
    .expect("question never appeared");
    poll_until(HANG_GUARD, || {
        (core
            .crew
            .bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state
            == Some(DelegatedTaskState::WaitingApproval))
        .then_some(())
    })
    .await;
    assert_eq!(
        core.crew
            .bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state,
        Some(DelegatedTaskState::WaitingApproval)
    );

    let mut answers = BTreeMap::new();
    answers.insert("q1".to_owned(), vec!["yes".to_owned()]);
    core.questions
        .answer(&question_id, answers, BTreeMap::new(), "person")
        .unwrap();
    await_signal("the answer reaching the script", &question_resolved).await;
    assert_eq!(
        core.crew
            .bot_drain
            .snapshot(&parent_id, &bot_id)
            .unwrap()
            .active_task_state,
        Some(DelegatedTaskState::Running)
    );

    hold_after_question.notify_one();
    assert_eq!(until_terminal(&core, &run.id).await, RunState::Completed);
    core.runs.shutdown().await;
}

#[tokio::test]
async fn channel_bot_child_run_sets_the_channel_bot_marker() {
    let seen: Arc<std::sync::Mutex<Vec<RunSpec>>> = Arc::default();
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.crew_preview = true;
    let core = Arc::new(Core::open(config).unwrap());
    core.runs.ensure_crew_bound(&core);
    core.gate
        .bind_review(Arc::new(crate::crew::GateReview(Arc::downgrade(&core))));
    core.engines.register(Arc::new(ScriptDriver {
        id: "script".into(),
        family: "script".into(),
        script: recording(&seen),
        capabilities: capabilities(),
        warms: false,
        update_script: "echo updated".into(),
        probes: Default::default(),
        start_failure: None,
        steer_log: None,
    }));
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("project", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let bot_thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id.clone()),
            engine: "script".into(),
            model: None,
            title: Some("Crew @build".into()),
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: std::collections::BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap();
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .persistent_child
        .insert(("parent-1".into(), "build".into()), bot_thread.id.clone());
    let run = core.runs.admit(&bot_thread.id, "inspect", "t").unwrap();
    assert_eq!(until_terminal(&core, &run.id).await, RunState::Completed);
    core.runs.shutdown().await;
    let specs = seen.lock().unwrap();
    assert_eq!(specs.len(), 1);
    assert!(
        specs[0].is_channel_bot(),
        "channel-bot child run carries the marker"
    );
    assert!(
        specs[0].crew_task.is_none(),
        "channel bots have no crew_task row"
    );
}
