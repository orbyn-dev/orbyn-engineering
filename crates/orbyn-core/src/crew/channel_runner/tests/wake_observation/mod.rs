//! Order 4 Slice A observation tests: deterministic probe/integration coverage for the
//! observation-only Chief wake probe. No live provider calls; stub engines only.

mod authority;
mod batching;
mod bounds;
mod callers;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    ActionKind, AgUiEvent, AuthState, BotEffort, CrewBotRole, CrewGoal, DelegationOrigin,
    EngineCapabilities, EngineTier, PermissionMode, PolicyDecision, PolicyEffect, RunState,
    UpdateThread,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{
    NewProject, NewThread, TempDir, register_stub_engine, stub_core, test_bot, test_profile,
    wait_until,
};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::crew::channel_runner::wake_observation::{WakeEdge, WakeObservationSnapshot};
use crate::crew::channel_wake::BotWakeOutcome;
use crate::error::Result as CoreResult;
use crate::store::{Admission, NewApproval};

fn test_config(data_dir: PathBuf) -> CoreConfig {
    let mut config = CoreConfig::new(data_dir, "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    config
}

fn descriptor() -> EngineDescriptor {
    EngineDescriptor {
        id: "alpha".into(),
        name: "Alpha".into(),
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

fn probe() -> EngineProbe {
    EngineProbe {
        path: std::env::current_exe().ok(),
        version: Some("1.0.0".into()),
        auth: Some(AuthState::NotApplicable),
        ..EngineProbe::default()
    }
}

/// A stub engine that counts starts and completes immediately, so wake runs settle like a
/// silent lead turn without any provider call.
pub(super) struct CountingDriver {
    pub(super) starts: Arc<AtomicUsize>,
}

#[async_trait]
impl EngineDriver for CountingDriver {
    fn descriptor(&self) -> EngineDescriptor {
        descriptor()
    }

    async fn probe(&self) -> EngineProbe {
        probe()
    }

    async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }

    async fn start_run(
        &self,
        _: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> CoreResult<RunHandle> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let task = tokio::spawn(async move {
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

/// A stub engine whose run stays running until cancelled or the test finishes it in the store.
struct HeldRunDriver;

#[async_trait]
impl EngineDriver for HeldRunDriver {
    fn descriptor(&self) -> EngineDescriptor {
        descriptor()
    }

    async fn probe(&self) -> EngineProbe {
        probe()
    }

    async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }

    async fn start_run(&self, _: RunSpec, _: mpsc::Sender<EngineEvent>) -> CoreResult<RunHandle> {
        let cancel = CancellationToken::new();
        let wait = cancel.clone();
        let task = tokio::spawn(async move {
            wait.cancelled().await;
        });
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}

pub(super) fn core_with_driver(dir: &TempDir, driver: Arc<dyn EngineDriver>) -> Arc<Core> {
    let core = Arc::new(Core::open(test_config(dir.path().join("data"))).unwrap());
    core.engines.register(driver);
    core.runs.ensure_crew_bound(&core);
    core
}

pub(super) async fn add_project_thread(
    core: &Arc<Core>,
    dir: &TempDir,
    name: &str,
    checks: Vec<String>,
) -> (String, String) {
    if core.workspace.root().is_err() {
        let root = crate::testing::library(&dir.path().join("library"));
        core.workspace
            .setup(orbyn_contracts::WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
    }
    let project_dir = dir.path().join(name);
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name,
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let mut profile = test_profile(&project.id, test_bot(BotEffort::Default));
    profile.checks = checks;
    core.crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();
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
    (project.id, thread.id)
}

async fn setup(dir: &TempDir, core: &Arc<Core>) -> (String, String) {
    add_project_thread(core, dir, "project", Vec::new()).await
}

fn outcome(task: &str, status: &str) -> BotWakeOutcome {
    BotWakeOutcome {
        bot_id: "builder".into(),
        bot_name: "Builder".into(),
        task_id: task.into(),
        status: status.into(),
        review_notice: None,
        summary: Some("ok".into()),
        error: None,
    }
}

fn goal_with(
    attempts: Vec<Value>,
    checks: Vec<&str>,
    baseline_head: &str,
    delivery: &str,
) -> CrewGoal {
    serde_json::from_value(json!({
        "id": "goal-observation",
        "state": "active",
        "baseline_head": baseline_head,
        "checks": checks,
        "created_at": "2026-12-18T00:00:00Z",
        "updated_at": "2026-12-18T00:00:01Z",
        "plan": {
            "objective": "ship the observation",
            "acceptance": "checks pass",
            "delivery": delivery,
            "steps": [
                {"id": "work-1", "title": "Work", "kind": "work", "depends_on": []},
                {"id": "deliver", "title": "Deliver", "kind": "delivery", "depends_on": ["work-1"]}
            ]
        },
        "attempts": attempts
    }))
    .unwrap()
}

fn idle_goal() -> CrewGoal {
    serde_json::from_value(json!({
        "id": "goal-observation-idle",
        "state": "active",
        "baseline_head": "",
        "checks": [],
        "created_at": "2026-12-18T00:00:00Z",
        "updated_at": "2026-12-18T00:00:01Z",
        "plan": {
            "objective": "ship the observation",
            "acceptance": "checks pass",
            "delivery": "patch",
            "steps": [
                {"id": "work-1", "title": "Work", "kind": "work", "depends_on": []},
                {"id": "verify", "title": "Verify", "kind": "check", "depends_on": ["work-1"]},
                {"id": "review", "title": "Review", "kind": "review", "depends_on": ["work-1"]}
            ]
        },
        "attempts": []
    }))
    .unwrap()
}

pub(super) fn ci_wait_attempt() -> Value {
    json!({
        "task_id": "deliver-1",
        "step_id": "deliver",
        "bot_id": "chief",
        "bot_name": "Lead",
        "reason": "delivery",
        "state": "running",
        "queued_at": "2026-12-18T00:00:00Z",
        "started_at": "2026-12-18T00:00:01Z",
        "evidence": "Waiting for CI digest run1\nPending"
    })
}

fn insert_goal(core: &Core, thread_id: &str, goal: CrewGoal) {
    core.store
        .insert_crew_goal_record(thread_id, None, goal)
        .unwrap();
}

fn record(core: &Core, project_id: &str, target: &str, edge: WakeEdge) -> WakeObservationSnapshot {
    let pending = core.observe_wake_before(target, edge);
    core.commit_wake_observation(pending, true);
    core.wake_observation_snapshot(project_id)
}

pub(super) async fn wait_for_wake_runs(
    core: &Core,
    starts: &AtomicUsize,
    expected: usize,
    parent: &str,
) {
    let settled = wait_until(2000, Duration::from_millis(10), || {
        let thread = core.store.thread(parent).ok()?;
        (starts.load(Ordering::SeqCst) >= expected
            && thread.active_run.is_none()
            && core.store.list_queue(parent).ok()?.is_empty())
        .then_some(())
    })
    .await;
    assert!(settled.is_some(), "wake run did not settle");
    // Let post-enqueue bookkeeping finish without a timer sleep (CI hygiene forbids
    // new test sleeps); yields are deterministic for the in-process store writes.
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Trace {
    events: Vec<String>,
    starts: usize,
    wake_state: Option<String>,
    consecutive: u32,
    queue_len: usize,
    last_run: Option<String>,
}

fn wake_trace(core: &Core, parent: &str, starts: usize) -> Trace {
    let events = core
        .store
        .events_after(parent, 0, 300)
        .unwrap()
        .into_iter()
        .map(|row| match &row.event {
            AgUiEvent::TextMessageContent { delta, .. } if delta.contains("<crew-bot-results") => {
                "wake_prompt".to_owned()
            }
            AgUiEvent::TextMessageContent { delta, .. } if delta.contains("<crew-goal-wake") => {
                "goal_wake_prompt".to_owned()
            }
            AgUiEvent::TextMessageContent { .. } => "text".to_owned(),
            AgUiEvent::TextMessageStart { .. } => "text_start".to_owned(),
            AgUiEvent::TextMessageEnd { .. } => "text_end".to_owned(),
            AgUiEvent::RunStarted { .. } => "run_started".to_owned(),
            AgUiEvent::Custom { name, .. } if name.starts_with("crew.") => {
                format!("custom:{name}")
            }
            _ => "other".to_owned(),
        })
        .collect();
    let thread = core.store.thread(parent).unwrap();
    Trace {
        events,
        starts,
        wake_state: core
            .store
            .crew_channel_wake_state()
            .unwrap()
            .map(|state| state.replace(parent, "<thread>")),
        consecutive: core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .consecutive_wakes_for(parent),
        queue_len: core.store.list_queue(parent).unwrap().len(),
        last_run: thread.last_run_state.map(|state| format!("{state:?}")),
    }
}

async fn batch_wake_run(enabled: bool) -> (Trace, WakeObservationSnapshot) {
    let dir = TempDir::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let core = core_with_driver(
        &dir,
        Arc::new(CountingDriver {
            starts: starts.clone(),
        }),
    );
    core.set_wake_observation_enabled(enabled);
    let (project_id, parent) = setup(&dir, &core).await;
    for (batch, task) in [("batch-run-1", "task-1"), ("batch-run-2", "task-2")] {
        {
            let mut reg = core.crew.channel_runs.lock().unwrap();
            reg.wake.register_delegation(&parent, batch, task);
            reg.wake
                .on_parent_run_ended(&parent, batch, RunState::Completed, 20);
        }
        core.record_cos_wake_outcome(&parent, &project_id, outcome(task, "Done"));
        let expected = if batch == "batch-run-1" { 1 } else { 2 };
        wait_for_wake_runs(&core, &starts, expected, &parent).await;
    }
    let snapshot = core.wake_observation_snapshot(&project_id);
    let trace = wake_trace(&core, &parent, starts.load(Ordering::SeqCst));
    core.runs.shutdown().await;
    (trace, snapshot)
}
