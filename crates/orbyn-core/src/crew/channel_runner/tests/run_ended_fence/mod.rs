use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, BotEffort, BotSessionState, CrewBotRole, DelegationOrigin, EngineCapabilities,
    EngineTier, PermissionMode, RunState, WorkspaceSetup,
};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile, wait_until};
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::error::Result as CoreResult;
use crate::store::Admission;

struct FenceFixture {
    core: Arc<Core>,
    parent_id: String,
    child_id: String,
    task_2: String,
    r1_id: String,
}

fn admit_run(core: &Core, thread_id: &str, prompt: &str) -> String {
    core.store
        .admit_run(Admission {
            thread_id,
            prompt,
            actor: "crew",
        })
        .unwrap()
        .id
}

fn finish_run(core: &Core, run_id: &str, state: RunState) {
    core.store.finish_run(run_id, state, None).unwrap();
}

fn fence_run_id(core: &Core, child_id: &str) -> Option<String> {
    let reg = core.crew.channel_runs.lock().unwrap();
    reg.active_run_fence_by_child
        .get(child_id)
        .and_then(|f| f.run_id.clone())
}

fn builder_bot_state(core: &Core, parent_id: &str) -> (BotSessionState, String) {
    let b = core
        .crew_thread_bots(parent_id)
        .unwrap()
        .bots
        .into_iter()
        .find(|b| b.bot_id == "builder")
        .unwrap();
    (b.state, b.status_label)
}

fn bot_results(core: &Core, parent_id: &str) -> Vec<serde_json::Value> {
    core.store
        .events_after(parent_id, 0, 50)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == "crew.bot_result" => Some(value),
            _ => None,
        })
        .collect()
}

fn assert_cleared(core: &Core, child_id: &str) {
    let reg = core.crew.channel_runs.lock().unwrap();
    assert!(!reg.active_by_child.contains_key(child_id));
    assert!(!reg.active_run_fence_by_child.contains_key(child_id));
}

async fn setup_fixture(dir: &TempDir, driver: Option<Arc<dyn EngineDriver>>) -> FenceFixture {
    let core = stub_core(dir, Vec::new());
    let engine = match driver {
        Some(driver) => {
            let id = driver.descriptor().id;
            core.engines.register(driver);
            id
        }
        None => "alpha".to_owned(),
    };
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let cwd = repo_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &cwd,
            name: "fence",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let mut bot = test_bot(BotEffort::Default);
    bot.provider = engine.clone();
    let profile = core
        .crew_save_project_profile(&project.id, test_profile(&project.id, bot.clone()))
        .await
        .unwrap();
    let mk_thread = |title: &str, parent: Option<&str>| {
        core.store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: title.to_owned(),
                engine: engine.clone(),
                model: None,
                cwd: cwd.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: parent.map(str::to_owned),
                relation: parent.map(|_| "subagent".into()),
                scratch: false,
            })
            .unwrap()
            .id
    };
    let parent_id = mk_thread("parent", None);
    let child_id = mk_thread("Crew @builder", Some(&parent_id));

    let r1_id = admit_run(&core, &child_id, "task 1");
    finish_run(&core, &r1_id, RunState::Cancelled);

    let (ch, drain) = (&core.crew.channels, &core.crew.bot_drain);
    let (task_2, _, _) = ch
        .dispatch_bot_delegation(&parent_id, &profile, &bot, "task 2", Vec::new(), 0)
        .unwrap();
    drain.try_acquire(&parent_id, "builder", 4).unwrap();
    let snap = drain.grant_execution(&parent_id, "builder").unwrap();
    ch.sync_bot_executing(
        &parent_id,
        "builder",
        &snap,
        &child_id,
        None,
        Vec::new(),
        None,
    );
    core.crew.channel_runs.lock().unwrap().insert_active_child(
        child_id.clone(),
        ActiveChannelBotRun {
            parent_thread_id: parent_id.clone(),
            project_id: project.id,
            bot_id: "builder".into(),
            bot_name: "Builder".into(),
            role: CrewBotRole::Builder,
            worktree_isolated: false,
            task_id: task_2.clone(),
            depth: 0,
            origin: DelegationOrigin::ChiefOfStaff,
            batch_run_id: None,
            caller_thread_id: None,
            worktree: None,
            owned_paths: Vec::new(),
            engine,
            reports_subagents: false,
            native_subagents: Default::default(),
            waiting_approval: false,
            execution_policy: Default::default(),
            turn_budget: 20,
            turns_used: 1,
            step_count: 0,
        },
    );
    FenceFixture {
        core,
        parent_id,
        child_id,
        task_2,
        r1_id,
    }
}

#[tokio::test]
async fn stale_run_ended_does_not_pop_or_settle_newer_task_on_reused_child() {
    let dir = TempDir::new();
    let f = setup_fixture(&dir, None).await;

    // 1. Delayed run_ended(child_a, R1) while T2 is mid-launch (fence run_id: None) leaves T2 intact.
    f.core.crew_channel_run_ended(&f.child_id, &f.r1_id).await;
    {
        let reg = f.core.crew.channel_runs.lock().unwrap();
        assert_eq!(reg.active_by_child[&f.child_id].task_id, f.task_2);
        let fence = &reg.active_run_fence_by_child[&f.child_id];
        assert_eq!((&fence.task_id, &fence.run_id), (&f.task_2, &None));
    }
    let snap = f
        .core
        .crew
        .bot_drain
        .snapshot(&f.parent_id, "builder")
        .unwrap();
    assert_eq!(snap.state, BotSessionState::Executing);

    // 2. Once R2 is admitted, stale run_ended(child_a, R1) still leaves T2 active and unsettled.
    let r2_id = admit_run(&f.core, &f.child_id, "task 2");
    f.core.note_crew_channel_run_admitted(&f.child_id, &r2_id);
    f.core.crew_channel_run_ended(&f.child_id, &f.r1_id).await;
    assert_eq!(fence_run_id(&f.core, &f.child_id), Some(r2_id.clone()));
    assert_eq!(
        builder_bot_state(&f.core, &f.parent_id).0,
        BotSessionState::Executing
    );
    assert!(
        bot_results(&f.core, &f.parent_id).is_empty(),
        "stale R1 must not post crew.bot_result"
    );

    // 3. When R2 completes, run_ended(child_a, R2) settles T2 normally.
    finish_run(&f.core, &r2_id, RunState::Completed);
    f.core.crew_channel_run_ended(&f.child_id, &r2_id).await;
    assert_cleared(&f.core, &f.child_id);
    assert_eq!(
        builder_bot_state(&f.core, &f.parent_id),
        (BotSessionState::Dormant, "Done".into())
    );
    let results = bot_results(&f.core, &f.parent_id);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["taskId"], f.task_2);
    assert_eq!(results[0]["status"], "Done");
}

#[tokio::test]
async fn note_crew_channel_run_admitted_refuses_terminal_run_and_never_overwrites_existing_fence() {
    let dir = TempDir::new();
    let f = setup_fixture(&dir, None).await;

    f.core.note_crew_channel_run_admitted(&f.child_id, &f.r1_id);
    assert_eq!(fence_run_id(&f.core, &f.child_id), None);

    let r2_id = admit_run(&f.core, &f.child_id, "task 2");
    f.core.note_crew_channel_run_admitted(&f.child_id, &r2_id);
    assert_eq!(fence_run_id(&f.core, &f.child_id), Some(r2_id.clone()));

    finish_run(&f.core, &r2_id, RunState::Completed);
    let r3_id = admit_run(&f.core, &f.child_id, "queued follow-up");
    f.core.note_crew_channel_run_admitted(&f.child_id, &r3_id);
    assert_eq!(fence_run_id(&f.core, &f.child_id), Some(r2_id));
}

#[tokio::test]
async fn enqueue_delegated_and_run_manager_launch_stamps_fence_and_blocks_stale_run_ended() {
    struct GatedDriver {
        started: Arc<Mutex<Vec<String>>>,
        release: Arc<Notify>,
    }

    #[async_trait]
    impl EngineDriver for GatedDriver {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: "gated".into(),
                name: "Gated".into(),
                tier: EngineTier::Acp,
                capabilities: EngineCapabilities {
                    streaming: true,
                    approvals: true,
                    permission_modes: PermissionMode::ALL.to_vec(),
                    ..Default::default()
                },
            }
        }
        async fn probe(&self) -> EngineProbe {
            EngineProbe {
                path: std::env::current_exe().ok(),
                version: Some("1.0.0".into()),
                auth: Some(orbyn_contracts::AuthState::NotApplicable),
                ..EngineProbe::default()
            }
        }
        async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
            Ok(None)
        }
        async fn start_run(
            &self,
            spec: RunSpec,
            events: mpsc::Sender<EngineEvent>,
        ) -> CoreResult<RunHandle> {
            self.started.lock().unwrap().push(spec.run_id);
            let release = self.release.clone();
            let task = tokio::spawn(async move {
                release.notified().await;
                let id = "m-t2".to_owned();
                for ev in [
                    AgUiEvent::TextMessageStart {
                        message_id: id.clone(),
                        role: "assistant".into(),
                    },
                    AgUiEvent::TextMessageContent {
                        message_id: id.clone(),
                        delta: "T2 done".into(),
                    },
                    AgUiEvent::TextMessageEnd { message_id: id },
                ] {
                    let _ = events.send(EngineEvent::Agui(ev)).await;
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

    let dir = TempDir::new();
    let started = Arc::new(Mutex::new(Vec::new()));
    let release = Arc::new(Notify::new());
    let driver: Arc<dyn EngineDriver> = Arc::new(GatedDriver {
        started: started.clone(),
        release: release.clone(),
    });
    let f = setup_fixture(&dir, Some(driver)).await;
    let root = crate::testing::library(&dir.path().join("library"));
    f.core
        .workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();

    f.core
        .runs
        .enqueue_delegated(&f.child_id, "task 2", &Default::default())
        .unwrap();
    let r2_id = wait_until(200, Duration::from_millis(10), || {
        started.lock().unwrap().first().cloned()
    })
    .await
    .expect("GatedDriver must start R2");

    assert_eq!(fence_run_id(&f.core, &f.child_id), Some(r2_id));
    f.core.crew_channel_run_ended(&f.child_id, &f.r1_id).await;
    assert!(
        f.core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .active_by_child
            .contains_key(&f.child_id)
    );

    release.notify_one();
    let settled = wait_until(300, Duration::from_millis(10), || {
        (builder_bot_state(&f.core, &f.parent_id) == (BotSessionState::Dormant, "Done".into()))
            .then_some(())
    })
    .await;
    assert!(settled.is_some(), "T2 must settle when R2 completes");
    assert_cleared(&f.core, &f.child_id);
    f.core.runs.shutdown().await;
}

#[tokio::test]
async fn tool_denial_evidence_belongs_only_to_the_failed_worker_run() {
    use crate::store::AuditRecord;
    use orbyn_contracts::{ActionKind, PolicyEffect};
    for (same_run, same_thread, kind, expected) in [
        (true, true, ActionKind::Tool, Some("tool_denied")),
        (false, true, ActionKind::Tool, None),
        (true, false, ActionKind::Tool, None),
        (true, true, ActionKind::Command, None),
    ] {
        let dir = TempDir::new();
        let f = setup_fixture(&dir, None).await;
        let run = admit_run(&f.core, &f.child_id, "task 2");
        f.core.note_crew_channel_run_admitted(&f.child_id, &run);
        f.core
            .store
            .append_audit(&AuditRecord {
                actor: "engine:alpha".into(),
                action: "action.deny".into(),
                target: "sensitive-target".into(),
                decision: Some(PolicyEffect::Deny),
                source: "crew_lease".into(),
                thread_id: Some(
                    if same_thread {
                        &f.child_id
                    } else {
                        &f.parent_id
                    }
                    .clone(),
                ),
                run_id: Some(if same_run { &run } else { &f.r1_id }.clone()),
                detail: serde_json::json!({"kind": kind}),
            })
            .unwrap();
        f.core
            .store
            .finish_run(&run, RunState::Failed, Some("Worker failed."))
            .unwrap();
        f.core.crew_channel_run_ended(&f.child_id, &run).await;
        let results = bot_results(&f.core, &f.parent_id);
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0].get("recovery").and_then(|v| v.as_str()),
            expected
        );
        assert_eq!(
            results[0].get("parentThreadId").and_then(|v| v.as_str()),
            expected.map(|_| f.parent_id.as_str())
        );
        assert!(!results[0].to_string().contains("sensitive-target"));
    }
}
