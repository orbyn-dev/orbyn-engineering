mod titles;

use orbyn_contracts::{
    BotEffort, CrewBotRole, CrewGoal, CrewGoalPlan, CrewGoalStep, DelegationOrigin, RunState,
    SessionPlan, SessionPlanStep, ShellEvent, UpdateSessionPlan,
};
use serde_json::json;

use super::{
    NewThread, TempDir, add_project_and_thread, cos_binding, stub_core, test_bot, test_profile,
};
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::crew::flow::helpers::NativeSubagentTracker;
use crate::crew::goal::CrewGoalStore;
use crate::store::Admission;

fn setup_team_thread(dir: &TempDir) -> (std::sync::Arc<crate::app::Core>, String, String) {
    let core = stub_core(dir, Vec::new());
    let (project, parent) = add_project_and_thread(
        &core,
        dir,
        "project",
        "project",
        false,
        "Ship billing fix",
        "alpha",
    );
    (core, project.id, parent.id)
}

fn drain_plan_events(watch: &mut orbyn_host::shell::ShellWatch, thread_id: &str) -> usize {
    let expected = format!("session_plan:{thread_id}");
    let mut count = 0;
    while let Ok(ev) = watch.events.try_recv() {
        if matches!(ev, ShellEvent::DataChanged { ref what } if what == &expected) {
            count += 1;
        }
    }
    count
}

async fn finish_fake_bot_run(
    core: &std::sync::Arc<crate::app::Core>,
    project_id: &str,
    parent_id: &str,
    task_id: &str,
    bot_id: &str,
    state: RunState,
) {
    let child = core
        .store
        .create_thread(NewThread {
            project_id: project_id.to_owned(),
            title: format!("Crew @{bot_id}"),
            engine: "alpha".into(),
            model: None,
            cwd: core.store.project(project_id).unwrap().path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent_id.to_owned()),
            relation: Some("crew".into()),
            scratch: false,
        })
        .unwrap();
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &child.id,
            prompt: "bot work",
            actor: "crew",
        })
        .unwrap();
    let err = (state == RunState::Failed).then_some("test failure");
    core.store.finish_run(&run.id, state, err).unwrap();
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .active_by_child
        .insert(
            child.id.clone(),
            ActiveChannelBotRun {
                parent_thread_id: parent_id.to_owned(),
                project_id: project_id.to_owned(),
                bot_id: bot_id.to_owned(),
                bot_name: "Builder".into(),
                role: CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: task_id.to_owned(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: None,
                caller_thread_id: None,
                worktree: None,
                owned_paths: Vec::new(),
                engine: "alpha".into(),
                reports_subagents: false,
                native_subagents: NativeSubagentTracker::default(),
                waiting_approval: false,
                turn_budget: 20,
                execution_policy: Default::default(),
                turns_used: 1,
                step_count: 0,
            },
        );
    core.crew_channel_run_ended(&child.id, &run.id).await;
}

#[tokio::test]
async fn cos_crew_delegate_auto_attaches_session_plan_and_emits_live_event() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup_team_thread(&dir);
    let bot = test_bot(BotEffort::Default);
    core.crew_save_project_profile(&project_id, test_profile(&project_id, bot))
        .await
        .unwrap();

    let mut watch = core.shell.watch();
    let binding = cos_binding(&project_id, &parent_id, "run-cos-1");
    let res = core
        .crew_delegate_tool(
            &binding,
            &json!({ "bot": "builder", "prompt": "Fix CSV invoice export rounding" }),
        )
        .await
        .unwrap();
    let task_id = res["task_id"].as_str().unwrap().to_owned();

    let state = core.store.session_plan(&parent_id).unwrap();
    assert_eq!(state.revision, 1);
    let plan = state
        .plan
        .expect("plan should auto-attach on crew_delegate");
    assert_eq!(plan.title, "Ship billing fix");
    assert_eq!(plan.steps.len(), 1);
    let step = &plan.steps[0];
    assert_eq!(step.id, task_id);
    assert_eq!(step.title, "Fix CSV invoice export rounding");
    assert_eq!(step.owner_bot.as_deref(), Some("builder"));
    assert_eq!(step.status.as_deref(), Some("in_progress"));
    assert!(!step.completed);
    assert!(
        drain_plan_events(&mut watch, &parent_id) >= 1,
        "auto-attach must emit session_plan DataChanged event"
    );
}

#[tokio::test]
async fn worker_progress_waits_for_the_lead_plan_receipt() {
    use std::sync::mpsc;
    use std::time::Duration;

    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup_team_thread(&dir);
    let profile = test_profile(&project_id, test_bot(BotEffort::Default));
    core.crew_save_project_profile(&project_id, profile)
        .await
        .unwrap();
    let parent = core.store.thread(&parent_id).unwrap();
    core.sync_session_plan_on_delegate(&parent, "task", None, "builder", "Fix export", false);
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &parent_id,
            prompt: "Review progress",
            actor: "crew",
        })
        .unwrap();

    std::thread::scope(|scope| {
        let guard = core.guard_lead_plan(&parent, true).expect("Crew lead");
        let state = core.store.session_plan(&parent_id).unwrap();
        let stamp = crate::store::SoloPlanStamp {
            plan_id: Some(state.plan.unwrap().id),
            revision: state.revision,
            constraints_masked: false,
        };
        let (started, waiting) = mpsc::sync_channel(0);
        let (finished, done) = mpsc::channel();
        let worker = core.clone();
        let thread = parent_id.clone();
        scope.spawn(move || {
            started.send(()).unwrap();
            worker.sync_session_plan_step_status(
                &thread,
                "task",
                "builder",
                "completed",
                None,
                false,
            );
            finished.send(()).unwrap();
        });
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            done.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        core.store
            .prepare_solo_plan(&run.id, &parent_id, &project_id, &stamp, false)
            .unwrap();
        drop(guard);
        done.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    let updated = core.store.session_plan(&parent_id).unwrap();
    assert_eq!(updated.revision, 2);
    assert!(updated.plan.unwrap().steps[0].completed);
}

#[tokio::test]
async fn delegated_bot_completion_failure_and_cancel_sync_step_status_and_bump_revision() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup_team_thread(&dir);
    let parent = core.store.thread(&parent_id).unwrap();

    let mut watch = core.shell.watch();
    core.sync_session_plan_on_delegate(
        &parent,
        "task-ok",
        None,
        "builder",
        "Implement pagination",
        false,
    );
    core.sync_session_plan_on_delegate(&parent, "task-fail", None, "builder", "Add tests", false);
    core.sync_session_plan_on_delegate(
        &parent,
        "task-cancel",
        None,
        "builder",
        "Update docs",
        false,
    );
    assert_eq!(core.store.session_plan(&parent_id).unwrap().revision, 3);
    assert_eq!(drain_plan_events(&mut watch, &parent_id), 3);

    finish_fake_bot_run(
        &core,
        &project_id,
        &parent_id,
        "task-ok",
        "builder",
        RunState::Completed,
    )
    .await;
    finish_fake_bot_run(
        &core,
        &project_id,
        &parent_id,
        "task-fail",
        "builder",
        RunState::Failed,
    )
    .await;
    finish_fake_bot_run(
        &core,
        &project_id,
        &parent_id,
        "task-cancel",
        "builder",
        RunState::Cancelled,
    )
    .await;

    let state = core.store.session_plan(&parent_id).unwrap();
    assert_eq!(state.revision, 6);
    let steps = &state.plan.unwrap().steps;
    assert_eq!(steps[0].status.as_deref(), Some("completed"));
    assert!(steps[0].completed);
    assert_eq!(steps[1].status.as_deref(), Some("failed"));
    assert!(!steps[1].completed);
    assert_eq!(steps[2].status.as_deref(), Some("cancelled"));
    assert!(!steps[2].completed);
    assert_eq!(drain_plan_events(&mut watch, &parent_id), 3);
}

#[tokio::test]
async fn human_authored_plan_fields_and_manual_steps_survive_delegation_and_completion() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup_team_thread(&dir);
    let parent = core.store.thread(&parent_id).unwrap();

    let human = SessionPlan {
        id: String::new(),
        title: "Human Release Plan".into(),
        markdown: "Hand-written rollout notes".into(),
        constraints: "Zero downtime only".into(),
        steps: vec![SessionPlanStep {
            id: "manual-1".into(),
            title: "Verify staging metrics".into(),
            completed: true,
            acceptance: Some("p99 < 200ms".into()),
            evidence: Some("Checked Grafana dashboard".into()),
            ..Default::default()
        }],
    };
    core.store
        .update_session_plan(
            &parent_id,
            &UpdateSessionPlan {
                expected_revision: 0,
                plan: Some(human),
            },
        )
        .unwrap();

    core.sync_session_plan_on_delegate(
        &parent,
        "task-bot-1",
        None,
        "builder",
        "Patch retry backoff",
        false,
    );
    finish_fake_bot_run(
        &core,
        &project_id,
        &parent_id,
        "task-bot-1",
        "builder",
        RunState::Completed,
    )
    .await;

    let state = core.store.session_plan(&parent_id).unwrap();
    assert_eq!(state.revision, 3);
    let plan = state.plan.unwrap();
    assert_eq!(plan.title, "Human Release Plan");
    assert_eq!(plan.markdown, "Hand-written rollout notes");
    assert_eq!(plan.constraints, "Zero downtime only");
    assert_eq!(plan.steps.len(), 2);
    assert_eq!(plan.steps[0].id, "manual-1");
    assert_eq!(plan.steps[0].acceptance.as_deref(), Some("p99 < 200ms"));
    assert_eq!(
        plan.steps[0].evidence.as_deref(),
        Some("Checked Grafana dashboard")
    );
    assert!(plan.steps[0].completed);
    assert_eq!(plan.steps[1].id, "task-bot-1");
    assert_eq!(plan.steps[1].owner_bot.as_deref(), Some("builder"));
    assert_eq!(plan.steps[1].status.as_deref(), Some("completed"));
    assert!(plan.steps[1].completed);
}

#[tokio::test]
async fn detached_session_plan_is_not_reattached_by_delegate_or_bot_completion() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup_team_thread(&dir);
    let parent = core.store.thread(&parent_id).unwrap();

    core.store
        .update_session_plan(
            &parent_id,
            &UpdateSessionPlan {
                expected_revision: 0,
                plan: Some(SessionPlan {
                    id: String::new(),
                    title: "Initial".into(),
                    markdown: String::new(),
                    constraints: String::new(),
                    steps: Vec::new(),
                }),
            },
        )
        .unwrap();
    core.store
        .update_session_plan(
            &parent_id,
            &UpdateSessionPlan {
                expected_revision: 1,
                plan: None,
            },
        )
        .unwrap();

    core.sync_session_plan_on_delegate(
        &parent,
        "task-after-detach",
        None,
        "builder",
        "Run quick lint",
        false,
    );
    finish_fake_bot_run(
        &core,
        &project_id,
        &parent_id,
        "task-after-detach",
        "builder",
        RunState::Completed,
    )
    .await;

    let state = core.store.session_plan(&parent_id).unwrap();
    assert_eq!(state.revision, 2);
    assert!(
        state.plan.is_none(),
        "detached plan must not be reattached by direct delegate or passive bot completion"
    );
}

#[tokio::test]
async fn crew_goal_plan_auto_attaches_and_syncs_step_lifecycle_even_after_detach() {
    let dir = TempDir::new();
    let (core, _project_id, parent_id) = setup_team_thread(&dir);

    // Attach then detach to verify a brand-new CrewGoal re-attaches cleanly.
    core.store
        .update_session_plan(
            &parent_id,
            &UpdateSessionPlan {
                expected_revision: 0,
                plan: Some(SessionPlan {
                    id: String::new(),
                    title: "Old".into(),
                    markdown: String::new(),
                    constraints: String::new(),
                    steps: Vec::new(),
                }),
            },
        )
        .unwrap();
    core.store
        .update_session_plan(
            &parent_id,
            &UpdateSessionPlan {
                expected_revision: 1,
                plan: None,
            },
        )
        .unwrap();

    let mut watch = core.shell.watch();
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &parent_id,
            prompt: "Run as a Crew goal\nObjective: Fix date rollover\nAcceptance: All midnight tests pass\nDelivery: patch",
            actor: "person:crew_goal",
        })
        .unwrap();
    let pending = CrewGoal {
        id: "goal-1".into(),
        plan: CrewGoalPlan {
            objective: "Fix date rollover".into(),
            acceptance: "All midnight tests pass".into(),
            delivery: "patch".into(),
            steps: Vec::new(),
        },
        baseline_head: "abc123".into(),
        baseline_branch: Some("main".into()),
        checks: vec!["cargo test".into()],
        origin: None,
        state: "planning".into(),
        attempts: Vec::new(),
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        summary: None,
    };
    core.store
        .record_planning_goal(&parent_id, &run.id, &pending)
        .unwrap();

    let goal_plan = CrewGoalPlan {
        objective: "Fix date rollover".into(),
        acceptance: "All midnight tests pass".into(),
        delivery: "patch".into(),
        steps: vec![
            CrewGoalStep {
                id: "work-1".into(),
                title: "Update calendar logic".into(),
                kind: "work".into(),
                depends_on: Vec::new(),

                ..Default::default()
            },
            CrewGoalStep {
                id: "check-1".into(),
                title: "Run cargo test".into(),
                kind: "check".into(),
                depends_on: vec!["work-1".into()],

                ..Default::default()
            },
            CrewGoalStep {
                id: "review-1".into(),
                title: "Review calendar diff".into(),
                kind: "review".into(),
                depends_on: vec!["work-1".into()],

                ..Default::default()
            },
        ],
    };
    let goal = core
        .store
        .create_crew_goal_for_run(&parent_id, &run.id, goal_plan, None)
        .unwrap();
    core.sync_session_plan_from_goal(&parent_id, &goal, true);

    let state = core.store.session_plan(&parent_id).unwrap();
    assert_eq!(state.revision, 3);
    let plan = state.plan.expect("new CrewGoal must attach SessionPlan");
    assert_eq!(plan.title, "Fix date rollover");
    assert!(plan.markdown.contains("All midnight tests pass"));
    assert_eq!(plan.steps.len(), 3);
    assert_eq!(plan.steps[0].id, "work-1");
    assert_eq!(plan.steps[0].status.as_deref(), Some("pending"));
    assert_eq!(
        plan.steps[1].depends_on.as_deref(),
        Some(&["work-1".to_owned()][..])
    );
    assert!(drain_plan_events(&mut watch, &parent_id) >= 1);

    // Claim, start, and complete work-1 via record_goal_outcome -> syncs owner_bot + status!
    let bot = test_bot(BotEffort::Default);
    core.store
        .claim_crew_goal_bot(&parent_id, &goal.id, "work-1", "task-g1", &bot, "ready")
        .unwrap();
    core.record_goal_outcome(&parent_id, "task-g1", "running", None);
    let running = core.store.session_plan(&parent_id).unwrap();
    assert_eq!(running.revision, 4);
    assert_eq!(
        running.plan.as_ref().unwrap().steps[0].status.as_deref(),
        Some("in_progress")
    );
    assert_eq!(
        running.plan.as_ref().unwrap().steps[0].owner_bot.as_deref(),
        Some("builder")
    );

    core.record_goal_outcome(&parent_id, "task-g1", "succeeded", Some("Patched calendar"));

    let updated = core.store.session_plan(&parent_id).unwrap();
    assert_eq!(updated.revision, 5);
    let steps = &updated.plan.unwrap().steps;
    assert_eq!(steps[0].owner_bot.as_deref(), Some("builder"));
    assert_eq!(steps[0].status.as_deref(), Some("completed"));
    assert!(steps[0].completed);
    assert_eq!(steps[0].evidence.as_deref(), Some("Patched calendar"));
    assert!(!steps[1].completed);
    assert!(drain_plan_events(&mut watch, &parent_id) >= 1);
}
