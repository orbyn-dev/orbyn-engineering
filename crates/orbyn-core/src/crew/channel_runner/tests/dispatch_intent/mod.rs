//! Order 4 Slice C — keyed dispatch intent: deterministic race, retransmission, distinct work,
//! advisory overlap, paused visibility, crash/reservation recovery and store failure.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AuthState, BotEffort, BotFaceShape, BotSessionState, CrewBotConfig, CrewBotRole,
    EngineCapabilities, EngineTier, PermissionMode, WorkspaceSetup,
};
use serde_json::json;
use tokio::sync::{Notify, mpsc};

use super::{
    NewProject, NewThread, TempDir, stub_core, test_bot, test_profile, wait_for_drained_failures,
    wait_until,
};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::dispatch_intent::{DispatchKeyInputs as KeyInputs, dispatch_intent_key};
use crate::error::{CoreError, Result as CoreResult};
use crate::governance::approvals::RunScope;
use crate::tools::mcp::McpBinding;

mod goal;
mod keys;
mod queued;
mod recovery;

const PREFIX: &str =
    "Add the focus trap to the settings dialog and keep the keyboard check current";

struct BlockingDriver {
    starts: Arc<AtomicUsize>,
    release: Arc<Notify>,
}

#[async_trait]
impl EngineDriver for BlockingDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "alpha".into(),
            name: "alpha".into(),
            tier: EngineTier::Acp,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: true,
                sandbox: true,
                managed: true,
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

    async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }

    async fn start_run(&self, _: RunSpec, _: mpsc::Sender<EngineEvent>) -> CoreResult<RunHandle> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let _ = tokio::time::timeout(Duration::from_secs(30), self.release.notified()).await;
        Err(CoreError::Invalid("blocking test released".into()))
    }
}

async fn blocking_core(dir: &TempDir) -> (Arc<Core>, Arc<AtomicUsize>, Arc<Notify>) {
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    let starts = Arc::new(AtomicUsize::new(0));
    let release = Arc::new(Notify::new());
    core.engines.register(Arc::new(BlockingDriver {
        starts: starts.clone(),
        release: release.clone(),
    }));
    core.runs.ensure_crew_bound(&core);
    (core, starts, release)
}

fn binding(project_id: &str, thread_id: &str, run_id: &str) -> McpBinding {
    McpBinding {
        scope: RunScope {
            run_id: run_id.into(),
            thread_id: thread_id.into(),
            project_id: project_id.into(),
            engine: "alpha".into(),
            family: "alpha".into(),
            mode: PermissionMode::FullAccess,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    }
}

async fn setup(
    core: &Arc<Core>,
    dir: &TempDir,
    bots: Vec<CrewBotConfig>,
) -> (String, String, McpBinding) {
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
    let thread = core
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
    let first = bots.first().expect("at least one bot").clone();
    let mut profile = test_profile(&project.id, first);
    profile.roster = bots;
    core.crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();
    let binding = binding(&project.id, &thread.id, "run-dispatch-1");
    (project.id, thread.id, binding)
}

async fn wait_started(core: &Arc<Core>, thread_id: &str, starts: &Arc<AtomicUsize>) {
    wait_until(800, Duration::from_millis(5), || {
        let snap = core.crew.bot_drain.snapshot(thread_id, "builder")?;
        (snap.state == BotSessionState::Executing && starts.load(Ordering::SeqCst) >= 1)
            .then_some(())
    })
    .await
    .expect("first assignment must start");
}

fn second_bot(id: &str, role: CrewBotRole) -> CrewBotConfig {
    CrewBotConfig {
        id: id.into(),
        name: id.into(),
        role,
        face_shape: BotFaceShape::Squircle,
        provider: "alpha".into(),
        model: "default".into(),
        worktree_isolated: false,
        ..test_bot(BotEffort::Default)
    }
}

#[allow(clippy::too_many_arguments)]
fn canonical_key(
    binding: &McpBinding,
    bot: &CrewBotConfig,
    prompt: &str,
    dispatch_key: &str,
    step: Option<&str>,
    revision: Option<&str>,
    owned_paths: &[String],
    parallel: bool,
    target_repo: Option<&str>,
) -> String {
    dispatch_intent_key(&KeyInputs {
        project_id: &binding.scope.project_id,
        thread_id: &binding.scope.thread_id,
        goal_id: None,
        goal_revision: revision,
        step_id: step,
        bot,
        prompt,
        owned_paths,
        parallel,
        target_repo,
        history_run_ids: &[],
        run_id: &binding.scope.run_id,
        dispatch_key: Some(dispatch_key),
    })
}

#[tokio::test]
async fn invalid_dispatch_keys_fail_closed_before_any_state_change() {
    let dir = TempDir::new();
    let (core, _starts, release) = blocking_core(&dir).await;
    let (project_id, thread_id, binding) =
        setup(&core, &dir, vec![test_bot(BotEffort::Default)]).await;
    let long = "a".repeat(129);
    for key in ["bad key", "line\nbreak", long.as_str(), "slash/key", ""] {
        let error = core
            .crew_delegate_tool(
                &binding,
                &json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":key}),
            )
            .await
            .expect_err("invalid dispatch_key must be refused");
        assert!(error.message.contains("dispatch_key_invalid"), "{error:?}");
        assert!(matches!(
            error.code,
            orbyn_contracts::ErrorCode::InvalidObject
        ));
    }
    let error = core
        .crew_delegate_tool(
            &binding,
            &json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":7}),
        )
        .await
        .expect_err("non-string dispatch_key must be refused");
    assert!(error.message.contains("dispatch_key_invalid"));
    assert_eq!(
        core.store.crew_dispatch_intent_count(&project_id).unwrap(),
        0
    );
    assert!(core.store.list_crew_bot_queue_items().unwrap().is_empty());
    assert!(core.crew_thread_bots(&thread_id).unwrap().bots.is_empty());
    release.notify_one();
    core.runs.shutdown().await;
}

#[tokio::test]
async fn concurrent_identical_keyed_dispatches_create_exactly_one_assignment() {
    let dir = TempDir::new();
    let (core, starts, release) = blocking_core(&dir).await;
    let (project_id, thread_id, binding) =
        setup(&core, &dir, vec![test_bot(BotEffort::Default)]).await;
    let args = json!({"bot":"builder", "prompt":PREFIX, "owned_paths":["crates/ui/src/settings/**"], "dispatch_key":"race-key-1"});
    let (first, second) = tokio::join!(
        core.crew_delegate_tool(&binding, &args),
        core.crew_delegate_tool(&binding, &args)
    );
    let first = first.expect("first concurrent call");
    let second = second.expect("second concurrent call");
    let task_first = first["task_id"].as_str().unwrap();
    let task_second = second["task_id"].as_str().unwrap();
    assert_eq!(
        task_first, task_second,
        "both responses must name the same task"
    );
    assert_eq!(
        usize::from(first["existing"] == true) + usize::from(second["existing"] == true),
        1,
        "exactly one call must report existing"
    );
    assert_eq!(
        core.store.crew_dispatch_intent_count(&project_id).unwrap(),
        1
    );
    wait_started(&core, &thread_id, &starts).await;
    let snap = core.crew.bot_drain.snapshot(&thread_id, "builder").unwrap();
    assert_eq!(snap.active_task_id.as_deref(), Some(task_first));
    assert_eq!(snap.queue_depth, 0);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    let bots = core.crew_thread_bots(&thread_id).unwrap().bots;
    assert_eq!(bots.len(), 1);
    assert_eq!(bots[0].active_task_id.as_deref(), Some(task_first));
    assert_eq!(bots[0].queue_depth, 0);
    release.notify_one();
    core.runs.shutdown().await;
}

#[tokio::test]
async fn retransmission_returns_running_prior_without_enqueuing_again() {
    let dir = TempDir::new();
    let (core, starts, release) = blocking_core(&dir).await;
    let (_project_id, thread_id, binding) =
        setup(&core, &dir, vec![test_bot(BotEffort::Default)]).await;
    let args = json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":"same-key-1"});
    let first = core.crew_delegate_tool(&binding, &args).await.unwrap();
    let task = first["task_id"].as_str().unwrap().to_owned();
    wait_started(&core, &thread_id, &starts).await;
    let retry = core.crew_delegate_tool(&binding, &args).await.unwrap();
    assert_eq!(retry["dispatched"], false, "{retry}");
    assert_eq!(retry["existing"], true, "{retry}");
    assert_eq!(retry["task_id"], task);
    assert_eq!(retry["prior_assignment"]["state"], "running", "{retry}");
    assert_eq!(retry["prior_assignment"]["thread_id"], thread_id);
    assert_eq!(retry["prior_assignment"]["task_id"], task);
    assert!(
        retry["overlap"].as_array().is_some_and(|a| a.is_empty()),
        "{retry}"
    );
    let snap = core.crew.bot_drain.snapshot(&thread_id, "builder").unwrap();
    assert_eq!(snap.active_task_id.as_deref(), Some(task.as_str()));
    assert_eq!(snap.queue_depth, 0);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    release.notify_one();
    core.runs.shutdown().await;
}

#[tokio::test]
async fn retransmission_after_failure_reports_failed_and_new_keys_or_runs_retry() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project_id, thread_id, binding) =
        setup(&core, &dir, vec![test_bot(BotEffort::Default)]).await;
    let args = json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":"fail-key-1"});
    let first = core.crew_delegate_tool(&binding, &args).await.unwrap();
    let task = first["task_id"].as_str().unwrap().to_owned();
    wait_for_drained_failures(&core, &thread_id, 1).await;
    let retry = core.crew_delegate_tool(&binding, &args).await.unwrap();
    assert_eq!(retry["existing"], true, "{retry}");
    assert_eq!(retry["task_id"], task);
    assert_eq!(retry["prior_assignment"]["state"], "failed", "{retry}");
    assert_eq!(
        core.store.crew_dispatch_intent_count(&project_id).unwrap(),
        1
    );

    let retry_args = json!({"bot":"builder", "prompt":PREFIX, "dispatch_key":"fail-key-2"});
    let retried = core
        .crew_delegate_tool(&binding, &retry_args)
        .await
        .unwrap();
    assert_eq!(retried["dispatched"], true, "{retried}");
    assert_eq!(retried["existing"], false, "{retried}");
    assert_ne!(retried["task_id"], task);
    wait_for_drained_failures(&core, &thread_id, 2).await;
    assert_eq!(
        core.store.crew_dispatch_intent_count(&project_id).unwrap(),
        2
    );

    let next_run = self::binding(&project_id, &thread_id, "run-dispatch-2");
    let fresh = core
        .crew_delegate_tool(&next_run, &json!({"bot":"builder", "prompt":PREFIX}))
        .await
        .unwrap();
    assert_eq!(fresh["dispatched"], true, "{fresh}");
    assert_eq!(fresh["existing"], false, "{fresh}");
    assert_ne!(fresh["task_id"], retried["task_id"]);
    wait_for_drained_failures(&core, &thread_id, 3).await;
    core.runs.shutdown().await;
}

#[tokio::test]
async fn paused_task_is_visible_and_a_new_key_does_not_settle_it() {
    let dir = TempDir::new();
    let (core, starts, release) = blocking_core(&dir).await;
    let (project_id, thread_id, binding) =
        setup(&core, &dir, vec![test_bot(BotEffort::Default)]).await;
    let args = json!({"bot":"builder", "prompt":PREFIX, "owned_paths":["src/**"], "dispatch_key":"pause-key-1"});
    let first = core.crew_delegate_tool(&binding, &args).await.unwrap();
    let paused_task = first["task_id"].as_str().unwrap().to_owned();
    wait_started(&core, &thread_id, &starts).await;
    let paused = core.crew.channels.pause_bot_task(
        &thread_id,
        "builder",
        &paused_task,
        "Waiting on you".into(),
        None,
        None,
    );
    assert!(paused.is_some(), "pause must reach the live session");
    let snap = core.crew.bot_drain.snapshot(&thread_id, "builder").unwrap();
    assert_eq!(snap.state, BotSessionState::Paused);
    let visible = core.crew_thread_bots(&thread_id).unwrap();
    assert_eq!(visible.bots[0].state, BotSessionState::Paused);
    assert_eq!(
        visible.bots[0].active_task_id.as_deref(),
        Some(paused_task.as_str())
    );

    let same = core.crew_delegate_tool(&binding, &args).await.unwrap();
    assert_eq!(same["existing"], true, "{same}");
    assert_eq!(same["task_id"], paused_task);
    assert_eq!(same["prior_assignment"]["state"], "paused", "{same}");
    assert_eq!(
        core.crew
            .bot_drain
            .snapshot(&thread_id, "builder")
            .unwrap()
            .state,
        BotSessionState::Paused
    );

    let new_key = json!({"bot":"builder", "prompt":PREFIX, "owned_paths":["src/**"], "dispatch_key":"pause-key-2"});
    let second = core.crew_delegate_tool(&binding, &new_key).await.unwrap();
    assert_eq!(second["dispatched"], true, "{second}");
    assert_eq!(second["existing"], false, "{second}");
    assert_ne!(second["task_id"], paused_task);
    let warnings = second["overlap"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w == "same_bot_paused"),
        "new key must warn about the paused task: {second}"
    );
    let snap = core.crew.bot_drain.snapshot(&thread_id, "builder").unwrap();
    assert_eq!(
        snap.state,
        BotSessionState::Paused,
        "new key must not settle the pause"
    );
    assert_eq!(snap.active_task_id.as_deref(), Some(paused_task.as_str()));
    assert_eq!(
        snap.queue_depth, 1,
        "new attempt queues behind the paused task"
    );
    let visible = core.crew_thread_bots(&thread_id).unwrap();
    assert_eq!(visible.bots[0].state, BotSessionState::Paused);
    assert_eq!(
        visible.bots[0].active_task_id.as_deref(),
        Some(paused_task.as_str())
    );
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(
        core.store.crew_dispatch_intent_count(&project_id).unwrap(),
        2
    );
    release.notify_one();
    core.runs.shutdown().await;
}

#[tokio::test]
async fn same_bot_active_and_advisory_warnings_do_not_block_a_new_attempt() {
    let dir = TempDir::new();
    let (core, starts, release) = blocking_core(&dir).await;
    let (_project_id, thread_id, binding) =
        setup(&core, &dir, vec![test_bot(BotEffort::Default)]).await;
    let first = json!({"bot":"builder", "prompt":PREFIX, "owned_paths":["src/a.rs"], "dispatch_key":"active-key-1"});
    let one = core.crew_delegate_tool(&binding, &first).await.unwrap();
    wait_started(&core, &thread_id, &starts).await;
    let second = json!({"bot":"builder", "prompt":PREFIX, "owned_paths":["src/b.rs"], "dispatch_key":"active-key-2"});
    let two = core.crew_delegate_tool(&binding, &second).await.unwrap();
    assert_eq!(two["dispatched"], true, "{two}");
    assert_eq!(two["existing"], false, "{two}");
    assert_ne!(two["task_id"], one["task_id"]);
    let warnings = two["overlap"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w == "same_bot_active"), "{two}");
    assert_eq!(
        core.crew
            .bot_drain
            .snapshot(&thread_id, "builder")
            .unwrap()
            .queue_depth,
        1
    );
    release.notify_one();
    core.runs.shutdown().await;
}
