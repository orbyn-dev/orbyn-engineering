use orbyn_contracts::{
    BotEffort, BotFaceShape, BotSessionState, CrewBotConfig, CrewBotRole, CrewGlobalSettings,
    CrewThreadMode, DelegationOrigin, ProjectCrewProfileState, RunState, ThreadChannelState,
    ThreadPostRequest, ThreadRouteTarget,
};

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile};
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::store::Admission;

#[tokio::test]
async fn region_b_builder_review_gate_cos_direct_idle_turn_budget_and_auto_setup_work() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project_dir = dir.path().join("proj");
    std::fs::create_dir_all(&project_dir).unwrap();
    std::fs::write(project_dir.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "proj",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    // 1. auto_setup_new_projects = false keeps Unconfigured while gating in SetupGate.
    let mut settings = CrewGlobalSettings {
        auto_setup_new_projects: false,
        ..CrewGlobalSettings::default()
    };
    core.crew_save_global_settings(&settings).unwrap();
    let req_gate = ThreadPostRequest {
        project_id: project.id.clone(),
        text: "Build auth".into(),
        mode: Some(CrewThreadMode::Team),
        reply_to_task_id: None,
        run_solo_once: false,
        estimated_files: None,
        requires_new_test: false,
        target_bot_id: None,
    };
    let dec = core
        .crew_post_thread_channel(&parent.id, &req_gate)
        .await
        .unwrap();
    assert_eq!(dec.state, ThreadChannelState::SetupGate);
    assert_eq!(
        core.crew_project_profile(&project.id).await.unwrap().state,
        ProjectCrewProfileState::Unconfigured
    );

    // 2. auto_setup_new_projects = true auto-probes Unconfigured -> Proposed while still gating SetupGate.
    settings.auto_setup_new_projects = true;
    core.crew_save_global_settings(&settings).unwrap();
    let dec2 = core
        .crew_post_thread_channel(&parent.id, &req_gate)
        .await
        .unwrap();
    assert_eq!(dec2.state, ThreadChannelState::SetupGate);
    assert_eq!(
        core.crew_project_profile(&project.id).await.unwrap().state,
        ProjectCrewProfileState::Proposed
    );

    // 3. Saving Ready transitions SetupGate -> Routing on waiting thread!
    let builder = test_bot(BotEffort::Default);
    let reviewer = CrewBotConfig {
        id: "reviewer".into(),
        name: "Reviewer".into(),
        role: CrewBotRole::Reviewer,
        face_shape: BotFaceShape::Hex,
        face_style: Default::default(),
        face_color: "#22C55E".into(),
        provider: "alpha".into(),
        model: "default".into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let mut profile = test_profile(&project.id, builder.clone());
    profile.roster.push(reviewer.clone());
    profile.turn_budget = 1;
    let profile = core
        .crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();
    assert_eq!(
        core.crew_thread_bots(&parent.id).unwrap().state,
        ThreadChannelState::Routing
    );

    // 4. CoSDirect -> Idle when parent run ends with no live bots.
    let cos_dec = core
        .crew_post_thread_channel(&parent.id, &req_gate)
        .await
        .unwrap();
    assert_eq!(cos_dec.state, ThreadChannelState::CoSDirect);
    let cos_run = core
        .store
        .admit_run(Admission {
            thread_id: &parent.id,
            prompt: "Build auth",
            actor: "test",
        })
        .unwrap();
    core.store
        .finish_run(&cos_run.id, RunState::Completed, None)
        .unwrap();
    core.crew_parent_run_ended(&parent.id, &cos_run.id);
    assert_eq!(
        core.crew_thread_bots(&parent.id).unwrap().state,
        ThreadChannelState::Idle
    );

    // 5. Builder completes -> Reviewing. A completed reviewer with no
    //    answer releases the session but cannot approve or certify this batch.
    let builder_child = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Crew @builder".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let reviewer_child = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Crew @reviewer".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();

    let (b_task, _, _) = core
        .crew
        .channels
        .dispatch_bot_delegation(
            &parent.id,
            &profile,
            &builder,
            "build feature",
            vec!["src/a.rs".into()],
            0,
        )
        .unwrap();
    core.crew
        .bot_drain
        .try_acquire(&parent.id, "builder", 4)
        .unwrap();
    let b_exec = core
        .crew
        .bot_drain
        .grant_execution(&parent.id, "builder")
        .unwrap();
    core.crew.channels.sync_bot_executing(
        &parent.id,
        "builder",
        &b_exec,
        &builder_child.id,
        None,
        vec!["src/a.rs".into()],
        None,
    );
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.active_by_child.insert(
            builder_child.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: parent.id.clone(),
                project_id: project.id.clone(),
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: b_task.clone(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: None,
                caller_thread_id: None,
                worktree: None,
                owned_paths: vec!["src/a.rs".into()],
                engine: "claude".into(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 1,
                execution_policy: Default::default(),
                turns_used: 1,
                step_count: 0,
            },
        );
    }
    let b_run = core
        .store
        .admit_run(Admission {
            thread_id: &builder_child.id,
            prompt: "build",
            actor: "test",
        })
        .unwrap();
    core.store
        .finish_run(&b_run.id, RunState::Completed, None)
        .unwrap();
    core.crew_channel_run_ended(&builder_child.id, &b_run.id)
        .await;
    let after_builder = core.crew_thread_bots(&parent.id).unwrap();
    assert_eq!(after_builder.state, ThreadChannelState::Reviewing);
    assert!(
        after_builder
            .bots
            .iter()
            .find(|b| b.bot_id == "builder")
            .unwrap()
            .owned_paths
            .is_empty(),
        "settled builder must clear owned_paths"
    );

    // Empty reviewer reply -> unverified, with a retryable review scope.
    let (r_task, _, _) = core
        .crew
        .channels
        .dispatch_bot_delegation(&parent.id, &profile, &reviewer, "review diff", vec![], 0)
        .unwrap();
    assert_eq!(
        core.crew_thread_bots(&parent.id).unwrap().state,
        ThreadChannelState::Reviewing,
        "dispatching Reviewer while Reviewing must preserve Reviewing state"
    );
    core.crew
        .bot_drain
        .try_acquire(&parent.id, "reviewer", 4)
        .unwrap();
    let r_exec = core
        .crew
        .bot_drain
        .grant_execution(&parent.id, "reviewer")
        .unwrap();
    core.crew.channels.sync_bot_executing(
        &parent.id,
        "reviewer",
        &r_exec,
        &reviewer_child.id,
        None,
        vec![],
        None,
    );
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.active_by_child.insert(
            reviewer_child.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: parent.id.clone(),
                project_id: project.id.clone(),
                bot_id: "reviewer".into(),
                bot_name: "Reviewer".into(),
                role: CrewBotRole::Reviewer,
                worktree_isolated: false,
                task_id: r_task,
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: None,
                caller_thread_id: None,
                worktree: None,
                owned_paths: vec![],
                engine: "claude".into(),
                reports_subagents: true,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 1,
                execution_policy: Default::default(),
                turns_used: 1,
                step_count: 0,
            },
        );
    }
    let r_run = core
        .store
        .admit_run(Admission {
            thread_id: &reviewer_child.id,
            prompt: "review",
            actor: "test",
        })
        .unwrap();
    core.store
        .finish_run(&r_run.id, RunState::Completed, None)
        .unwrap();
    core.crew_channel_run_ended(&reviewer_child.id, &r_run.id)
        .await;
    assert_eq!(
        core.crew_thread_bots(&parent.id).unwrap().state,
        ThreadChannelState::Idle
    );

    assert!(
        core.crew
            .channels
            .close_substantial_work(&parent.id)
            .is_err()
    );
    let reviewed = core.crew_thread_bots(&parent.id).unwrap();
    let review = reviewed
        .bots
        .iter()
        .find(|b| b.bot_id == "reviewer")
        .unwrap();
    assert_eq!(review.status_label, "Failed");
    assert!(
        review
            .last_summary
            .as_deref()
            .unwrap()
            .contains("unverified")
    );

    // 6. Paused task can be deterministically re-enqueued via `"continue"`.
    let (tb_task, _, _) = core
        .crew
        .channels
        .dispatch_bot_delegation(&parent.id, &profile, &builder, "paused task", vec![], 0)
        .unwrap();
    let _ = core
        .crew
        .bot_drain
        .try_acquire(&parent.id, "builder", profile.max_parallel_bots)
        .unwrap();
    let exec = core
        .crew
        .bot_drain
        .grant_execution(&parent.id, "builder")
        .unwrap();
    core.crew.channels.sync_bot_executing(
        &parent.id,
        "builder",
        &exec,
        "w-paused-builder",
        None,
        vec![],
        None,
    );
    core.crew
        .channels
        .pause_bot_task(
            &parent.id,
            "builder",
            &tb_task,
            "Stopped".to_owned(),
            None,
            None,
        )
        .unwrap();
    let paused_bot = core
        .crew_thread_bots(&parent.id)
        .unwrap()
        .bots
        .into_iter()
        .find(|b| b.bot_id == "builder")
        .unwrap();
    assert_eq!(paused_bot.state, BotSessionState::Paused);
    assert_eq!(paused_bot.status_label, "Stopped");

    // User sends "continue" -> deterministically resumes the paused task.
    let cont_req = ThreadPostRequest {
        project_id: project.id.clone(),
        text: "continue".into(),
        mode: Some(CrewThreadMode::Team),
        reply_to_task_id: None,
        run_solo_once: false,
        estimated_files: None,
        requires_new_test: false,
        target_bot_id: None,
    };
    let cont_dec = core
        .crew
        .channels
        .post(
            &parent.id,
            &cont_req,
            &profile,
            &CrewGlobalSettings::default(),
        )
        .unwrap();
    assert_eq!(cont_dec.llm_routing_calls, 0);
    assert_eq!(
        cont_dec.target,
        ThreadRouteTarget::Continue {
            task_id: tb_task.clone(),
            bot_id: "builder".into(),
        }
    );
    assert_eq!(
        core.crew
            .bot_drain
            .snapshot(&parent.id, "builder")
            .unwrap()
            .state,
        BotSessionState::Queued
    );
    assert_eq!(core.crew.channels.task_turns_used(&parent.id, &tb_task), 0);

    core.runs.shutdown().await;
}
