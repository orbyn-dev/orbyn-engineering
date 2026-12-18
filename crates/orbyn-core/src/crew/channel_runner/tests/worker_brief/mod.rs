use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, CrewGoal, CrewGoalPlan, DelegationOrigin, EngineCapabilities,
    EngineTier, PermissionMode, WorkspaceSetup,
};
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile, wait_until};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::channel_runner::worker_brief::{
    BriefInput, Changes, MAX_BRIEF_CHARS, MAX_BRIEF_LINES, render, stale_notice,
};
use crate::crew::goal::CrewGoalStore;
use crate::governance::approvals::RunScope;
use crate::tools::mcp::McpBinding;

struct CaptureDriver {
    starts: Arc<AtomicUsize>,
    prompts: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl EngineDriver for CaptureDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "alpha".into(),
            name: "Alpha Capture".into(),
            tier: EngineTier::Acp,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: true,
                sandbox: true,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: std::env::current_exe().ok(),
            version: Some("1.0.0".into()),
            auth: Some(AuthState::NotApplicable),
            ..EngineProbe::default()
        }
    }

    async fn models(&self) -> crate::error::Result<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> crate::error::Result<RunHandle> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        self.prompts.lock().unwrap().push(spec.prompt);
        let task = tokio::spawn(async move {
            for event in [
                AgUiEvent::TextMessageStart {
                    message_id: "worker".into(),
                    role: "assistant".into(),
                },
                AgUiEvent::TextMessageContent {
                    message_id: "worker".into(),
                    delta: "Done.".into(),
                },
                AgUiEvent::TextMessageEnd {
                    message_id: "worker".into(),
                },
            ] {
                let _ = events.send(EngineEvent::Agui(event)).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        });
        Ok(RunHandle {
            cancel: CancellationToken::new(),
            task,
            input: None,
            control: None,
        })
    }
}

#[tokio::test]
async fn worker_launch_appends_the_bounded_brief_and_keeps_the_task_and_instructions() {
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    let starts = Arc::new(AtomicUsize::new(0));
    let prompts = Arc::new(Mutex::new(Vec::new()));
    core.engines.register(Arc::new(CaptureDriver {
        starts: starts.clone(),
        prompts: prompts.clone(),
    }));
    core.runs.ensure_crew_bound(&core);
    let library = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(library.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project_dir = dir.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "project",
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
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let bot = test_bot(BotEffort::Default);
    core.crew_save_project_profile(&project.id, test_profile(&project.id, bot))
        .await
        .unwrap();
    let binding = McpBinding {
        scope: RunScope {
            run_id: "run-worker-brief".into(),
            thread_id: parent.id.clone(),
            project_id: project.id.clone(),
            engine: "alpha".into(),
            family: "alpha".into(),
            mode: PermissionMode::FullAccess,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    };
    let reply = core
        .crew_delegate_tool(
            &binding,
            &json!({"bot": "builder", "prompt": "do the delegated task"}),
        )
        .await
        .expect("delegate");
    assert_eq!(reply["auto_wake"], true, "{reply}");

    let prompt = wait_until(3000, Duration::from_millis(10), || {
        prompts.lock().unwrap().first().cloned()
    })
    .await
    .unwrap_or_else(|| {
        panic!(
            "captured worker prompt; starts={} bots={:?} active={:?}",
            starts.load(Ordering::SeqCst),
            core.crew_thread_bots(&parent.id)
                .map(|b| format!("{:?}", b.bots)),
            core.crew
                .channel_runs
                .lock()
                .unwrap()
                .active_by_child
                .keys()
                .cloned()
                .collect::<Vec<_>>(),
        )
    });
    assert!(prompt.contains("You are Crew bot **Builder**"), "{prompt}");
    assert!(prompt.contains(
        "Report concise results, touched files, and verification checks run when finished."
    ));
    assert!(prompt.contains("Task:\ndo the delegated task"), "{prompt}");
    let brief_start = prompt.find("<crew-worker-brief ").expect("brief marker");
    let brief_end =
        prompt.find("</crew-worker-brief>").expect("brief close") + "</crew-worker-brief>".len();
    let brief = &prompt[brief_start..brief_end];
    assert!(brief.chars().count() <= MAX_BRIEF_CHARS);
    assert!(brief.lines().count() <= MAX_BRIEF_LINES);
    assert!(prompt.find("Task:\ndo the delegated task").unwrap() < brief_start);
    for marker in [
        "trust=\"data\" version=\"1\" digest=\"",
        "dependency-digest=\"",
        "ownership: bot=Builder (@builder) role=Builder task=",
        "origin=ChiefOfStaff",
        "dependencies: no_goal_step;",
        "last_result: last_result_unavailable; writer_tip=none;",
        "changes_since_read: none_recorded;",
        "shared_facts: shared_facts_unavailable;",
        "next_action: no_goal_step",
        "lookup: own files/git in this checkout",
    ] {
        assert!(prompt.contains(marker), "missing {marker}: {prompt}");
    }
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    core.runs.shutdown().await;
}

fn patch_plan() -> CrewGoalPlan {
    serde_json::from_value(json!({
        "objective": "Correct account dates",
        "acceptance": "Account midnight is respected",
        "delivery": "patch",
        "steps": [
            {"id":"prep","title":"Prepare fixtures","kind":"work","depends_on":[]},
            {"id":"dates","title":"Correct account dates","kind":"work","depends_on":["prep"]},
            {"id":"verify","title":"Run the tests","kind":"check","depends_on":["dates"]},
            {"id":"review","title":"Review the change","kind":"review","depends_on":["dates"]}
        ]
    }))
    .unwrap()
}

fn brief_for_dates(goal: &CrewGoal, changes: Changes) -> String {
    let origin = DelegationOrigin::ChiefOfStaff;
    let owned = vec!["src/dates.rs".to_string()];
    let input = BriefInput {
        bot_id: "builder",
        bot_name: "Builder",
        role: "Builder",
        task_id: "task-dates",
        depth: 0,
        origin: &origin,
        goal: Some(goal),
        step_id: Some("dates"),
        owned_paths: &owned,
        target_repo: None,
        worktree_isolated: false,
        changes,
    };
    render(&input)
}

#[tokio::test]
async fn changed_dependency_rebuilds_the_brief_and_emits_one_stale_line_on_context() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project_dir = dir.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "project",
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
            title: "chief".into(),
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
    let worker = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "worker".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let goal = core
        .store
        .create_crew_goal(&parent.id, patch_plan(), None)
        .unwrap();
    core.store
        .claim_crew_goal_step(
            &parent.id,
            &goal.id,
            "prep",
            "task-prep",
            "builder",
            "Builder",
            "This worker owns the step.",
        )
        .unwrap();
    core.store
        .mark_crew_goal_attempt(&parent.id, "task-prep", "running", None)
        .unwrap();
    core.store
        .mark_crew_goal_attempt(&parent.id, "task-prep", "succeeded", Some("RESULT: DONE"))
        .unwrap();
    core.store
        .claim_crew_goal_step(
            &parent.id,
            &goal.id,
            "dates",
            "task-dates",
            "builder",
            "Builder",
            "This worker owns the step.",
        )
        .unwrap();
    let before_goal = core.store.crew_goal(&parent.id).unwrap().unwrap();
    let old_brief = brief_for_dates(&before_goal, Changes::NoneRecorded);
    let old_prompt = format!(
        "{}\n\n{}",
        crate::crew::channel_runner::build_worker_prompt(
            &test_bot(BotEffort::Default),
            "task-dates",
            0,
            "Correct dates."
        ),
        old_brief
    );
    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.active_by_child.insert(
            worker.id.clone(),
            crate::crew::channel_runner::ActiveChannelBotRun {
                parent_thread_id: parent.id.clone(),
                project_id: project.id.clone(),
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                role: orbyn_contracts::CrewBotRole::Builder,
                worktree_isolated: false,
                task_id: "task-dates".into(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: None,
                caller_thread_id: None,
                worktree: None,
                owned_paths: vec!["src/dates.rs".into()],
                engine: "alpha".into(),
                reports_subagents: false,
                native_subagents: Default::default(),
                waiting_approval: false,
                execution_policy: Default::default(),
                turn_budget: 20,
                turns_used: 1,
                step_count: 0,
                turn_budget_hit: false,
            },
        );
    }
    let before_context = core
        .crew_turn_context(&worker, &old_prompt, &[])
        .unwrap_or_default();
    assert!(!before_context.contains("brief_stale"), "{before_context}");

    // A prerequisite changes before the next launch: evidence moves, digest moves.
    core.store
        .mutate_current_crew_goal(&parent.id, &goal.id, false, |goal| {
            if let Some(prep) = goal.attempts.iter_mut().find(|a| a.step_id == "prep") {
                prep.evidence = Some("RESULT: DONE\nprep evidence changed before launch".into());
            }
            Ok::<bool, crate::error::CoreError>(true)
        })
        .unwrap();
    let after_goal = core.store.crew_goal(&parent.id).unwrap().unwrap();
    let new_brief = brief_for_dates(&after_goal, Changes::NoneRecorded);
    assert_ne!(old_brief, new_brief);
    let dates = after_goal
        .plan
        .steps
        .iter()
        .find(|s| s.id == "dates")
        .unwrap();
    assert_eq!(
        stale_notice(&old_prompt, &after_goal, dates),
        Some(crate::crew::channel_runner::worker_brief::BRIEF_STALE_LINE)
    );
    let new_prompt = format!(
        "{}\n\n{}",
        crate::crew::channel_runner::build_worker_prompt(
            &test_bot(BotEffort::Default),
            "task-dates",
            0,
            "Correct dates."
        ),
        new_brief
    );
    assert_eq!(stale_notice(&new_prompt, &after_goal, dates), None);

    // The in-flight old prompt gets exactly one closed line; the refreshed prompt gets none.
    let stale_context = core
        .crew_turn_context(&worker, &old_prompt, &[])
        .expect("stale turn context");
    assert_eq!(
        stale_context
            .matches("brief_stale; dependency_changed; next_run_refreshes=1")
            .count(),
        1,
        "{stale_context}"
    );
    let fresh_context = core
        .crew_turn_context(&worker, &new_prompt, &[])
        .unwrap_or_default();
    assert!(!fresh_context.contains("brief_stale"), "{fresh_context}");
    // Detecting staleness starts no run and changes no task or goal.
    assert!(core.store.latest_run(&worker.id).unwrap().is_none());
    assert!(core.store.list_queue(&worker.id).unwrap().is_empty());
    assert!(core.store.list_queue(&parent.id).unwrap().is_empty());
    let unchanged = core.store.crew_goal(&parent.id).unwrap().unwrap();
    assert_eq!(unchanged.attempts.len(), after_goal.attempts.len());
    assert_eq!(unchanged.state, "active");
    core.runs.shutdown().await;
}
