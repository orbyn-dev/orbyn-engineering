//! Continuous-only execution policy: usage driver, legacy SQLite upgrade, and safety guardrails.

mod continuous;
mod decode;
mod snapshot;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, BotSessionState, CrewBotConfig, CrewExecutionMode,
    CrewExecutionPolicy, EXECUTION_POLICY_VERSION, EngineCapabilities, EngineTier, PermissionMode,
    ProjectCrewProfile, RunState, WorkspaceSetup,
};
use serde_json::json;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile, wait_until};
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::error::Result as CoreResult;

/// How one launched turn of the usage driver behaves: it reports `steps` non-compaction usage
/// events and can pause after `pause_at` events so a test can observe the active run.
#[derive(Clone, Copy)]
pub(super) struct RunPlan {
    pub(super) steps: usize,
    pub(super) pause_at: Option<usize>,
}

impl RunPlan {
    pub(super) fn steps(steps: usize) -> Self {
        Self {
            steps,
            pause_at: None,
        }
    }

    pub(super) fn paused_at(steps: usize, pause_at: usize) -> Self {
        Self {
            steps,
            pause_at: Some(pause_at),
        }
    }
}

type Gate = Arc<Mutex<VecDeque<oneshot::Receiver<()>>>>;

fn gate_queue() -> Gate {
    Arc::new(Mutex::new(VecDeque::new()))
}

fn push_gate(gates: &Gate) -> oneshot::Sender<()> {
    let (tx, rx) = oneshot::channel();
    gates.lock().unwrap().push_back(rx);
    tx
}

fn pop_gate(gates: &Gate) -> Option<oneshot::Receiver<()>> {
    gates.lock().unwrap().pop_front()
}

/// Deterministic engine for execution-policy tests. Every step is one `EngineEvent::Usage`
/// report counted by the real channel observer; the driver then says one line and completes.
/// Optional gates let a test inspect or edit the profile while the run is active.
pub(super) struct UsageDriver {
    plans: Vec<RunPlan>,
    started: Arc<AtomicUsize>,
    start_gates: Gate,
    step_gates: Gate,
    finish_gates: Gate,
}

impl UsageDriver {
    pub(super) fn new(plans: Vec<RunPlan>) -> Self {
        Self {
            plans,
            started: Arc::new(AtomicUsize::new(0)),
            start_gates: gate_queue(),
            step_gates: gate_queue(),
            finish_gates: gate_queue(),
        }
    }

    pub(super) fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }

    pub(super) fn start_gate(&self) -> oneshot::Sender<()> {
        push_gate(&self.start_gates)
    }

    pub(super) fn step_gate(&self) -> oneshot::Sender<()> {
        push_gate(&self.step_gates)
    }

    pub(super) fn finish_gate(&self) -> oneshot::Sender<()> {
        push_gate(&self.finish_gates)
    }
}

pub(super) fn register_usage_driver(core: &Arc<Core>, driver: &Arc<UsageDriver>) {
    let engine: Arc<dyn EngineDriver> = driver.clone();
    core.engines.register(engine);
}

pub(super) fn usage_bot() -> CrewBotConfig {
    let mut bot = test_bot(BotEffort::Default);
    bot.provider = "usage".to_owned();
    bot
}

#[async_trait]
impl EngineDriver for UsageDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "usage".into(),
            name: "Usage".into(),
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

    async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }

    async fn start_run(
        &self,
        _spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> CoreResult<RunHandle> {
        let run_index = self.started.fetch_add(1, Ordering::SeqCst);
        let plan = self
            .plans
            .get(run_index)
            .or_else(|| self.plans.last())
            .copied()
            .unwrap_or_else(|| RunPlan::steps(0));
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let start_gates = self.start_gates.clone();
        let step_gates = self.step_gates.clone();
        let finish_gates = self.finish_gates.clone();
        let task = tokio::spawn(async move {
            if let Some(rx) = pop_gate(&start_gates) {
                tokio::select! {
                    _ = rx => {}
                    _ = stop.cancelled() => {
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                            .await;
                        return;
                    }
                }
            }
            for step in 1..=plan.steps {
                if stop.is_cancelled() {
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                        .await;
                    return;
                }
                let usage = orbyn_contracts::ThreadUsage {
                    total_tokens: Some(1_000 + step as u64),
                    context_window: Some(100_000),
                    raw: json!({ "input_tokens": 500, "output_tokens": 500 }),
                };
                if events.send(EngineEvent::Usage(usage)).await.is_err() {
                    return;
                }
                if plan.pause_at == Some(step)
                    && let Some(rx) = pop_gate(&step_gates)
                {
                    tokio::select! {
                        _ = rx => {}
                        _ = stop.cancelled() => {
                            let _ = events
                                .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                                .await;
                            return;
                        }
                    }
                }
            }
            if let Some(rx) = pop_gate(&finish_gates) {
                tokio::select! {
                    _ = rx => {}
                    _ = stop.cancelled() => {
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                            .await;
                        return;
                    }
                }
            }
            let message_id = format!("usage-{run_index}");
            for event in [
                AgUiEvent::TextMessageStart {
                    message_id: message_id.clone(),
                    role: "assistant".into(),
                },
                AgUiEvent::TextMessageContent {
                    message_id: message_id.clone(),
                    delta: "usage steps complete".into(),
                },
                AgUiEvent::TextMessageEnd { message_id },
            ] {
                if events.send(event.into()).await.is_err() {
                    return;
                }
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        });
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}

pub(super) async fn setup(dir: &TempDir) -> (Arc<Core>, String, String) {
    let core = stub_core(dir, Vec::new());
    let root = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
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
    (core, project.id, parent.id)
}

pub(super) fn legacy_ready_profile(project_id: &str) -> ProjectCrewProfile {
    serde_json::from_value(json!({
        "project_id": project_id,
        "state": "ready",
        "roster": [{
            "id": "builder",
            "name": "Builder",
            "role": "builder",
            "face_shape": "squircle",
            "face_color": "#4F8EF7",
            "provider": "usage",
            "model": "default",
            "effort": "medium",
            "enabled": true
        }],
        "max_parallel_bots": 4,
        "turn_budget": 20,
        "cleanup_worktrees": true,
        "max_depth": 1
    }))
    .unwrap()
}

pub(super) async fn save_mode_profile(
    core: &Arc<Core>,
    project_id: &str,
    mode: CrewExecutionMode,
    turn_budget: u32,
) -> ProjectCrewProfile {
    let mut profile = test_profile(project_id, usage_bot());
    profile.turn_budget = turn_budget;
    profile.execution_policy = Some(CrewExecutionPolicy {
        version: EXECUTION_POLICY_VERSION,
        mode,
    });
    core.crew_save_project_profile(project_id, profile)
        .await
        .unwrap()
}

pub(super) fn dispatch(
    core: &Arc<Core>,
    parent: &str,
    profile: &ProjectCrewProfile,
    prompt: &str,
) -> String {
    let bot = usage_bot();
    let (task_id, _, _) = core
        .crew
        .channels
        .dispatch_bot_delegation(parent, profile, &bot, prompt, Vec::new(), 0)
        .unwrap();
    task_id
}

pub(super) async fn wait_for_bot_state(
    core: &Arc<Core>,
    parent: &str,
    state: BotSessionState,
    label: &str,
) {
    let ok = wait_until(500, Duration::from_millis(10), || {
        let bots = core.crew_thread_bots(parent).ok()?;
        let builder = bots.bots.iter().find(|b| b.bot_id == "builder")?;
        (builder.state == state && builder.status_label == label).then_some(())
    })
    .await
    .is_some();
    assert!(ok, "builder did not reach {state:?} / {label}");
}

#[derive(Clone)]
pub(super) struct ActiveSnapshot {
    pub(super) child_id: String,
    pub(super) step_count: u32,
    pub(super) turn_budget: u32,
    pub(super) execution_policy: CrewExecutionPolicy,
}

pub(super) async fn wait_for_step(core: &Arc<Core>, task_id: &str, want: u32) -> ActiveSnapshot {
    let snap = wait_until(500, Duration::from_millis(10), || {
        let reg = core.crew.channel_runs.lock().unwrap();
        reg.active_by_child
            .iter()
            .find(|(_, run)| run.task_id == task_id)
            .and_then(|(child_id, run)| {
                (run.step_count == want).then(|| ActiveSnapshot {
                    child_id: child_id.clone(),
                    step_count: run.step_count,
                    turn_budget: run.turn_budget,
                    execution_policy: run.execution_policy.clone(),
                })
            })
    })
    .await;
    snap.unwrap_or_else(|| panic!("step count {want} was not observed for task {task_id}"))
}

pub(super) async fn wait_for_driver_started(driver: &UsageDriver, want: usize) {
    let ok = wait_until(500, Duration::from_millis(10), || {
        (driver.started() >= want).then_some(())
    })
    .await
    .is_some();
    assert!(ok, "usage driver did not start {want} run(s)");
}

pub(super) async fn wait_for_run_state(core: &Arc<Core>, run_id: &str, want: RunState) {
    let ok = wait_until(500, Duration::from_millis(10), || {
        (core.store.run(run_id).ok()?.state == want).then_some(())
    })
    .await
    .is_some();
    assert!(ok, "run {run_id} did not reach {want:?}");
}

#[tokio::test]
async fn new_project_defaults_continuous_and_omitted_save_keeps_continuous() {
    let dir = TempDir::new();
    let (core, project_id, _parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(Vec::new()));
    register_usage_driver(&core, &driver);

    let fresh = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(
        fresh.execution_policy,
        Some(CrewExecutionPolicy::continuous()),
        "a brand-new project defaults to continuous v1"
    );
    assert_eq!(
        fresh.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );

    let mut omitted = test_profile(&project_id, usage_bot());
    omitted.execution_policy = None;
    let saved = core
        .crew_save_project_profile(&project_id, omitted)
        .await
        .unwrap();
    assert_eq!(
        saved.execution_policy,
        Some(CrewExecutionPolicy::continuous())
    );
}

#[tokio::test]
async fn legacy_sqlite_finite_row_upgrades_to_continuous_while_preserving_safety_guardrails() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(vec![RunPlan::steps(25)]));
    register_usage_driver(&core, &driver);

    // 1. Insert a raw legacy SQLite project_preferences row storing `"execution_policy": "finite"`
    //    with turn_budget 20 and no explicit chief_wake_ceiling.
    let legacy_raw = json!({
        "project_id": project_id,
        "state": "ready",
        "roster": [{
            "id": "builder",
            "name": "Builder",
            "role": "builder",
            "face_shape": "squircle",
            "face_color": "#4F8EF7",
            "provider": "usage",
            "model": "default",
            "effort": "medium",
            "enabled": true
        }],
        "max_parallel_bots": 4,
        "turn_budget": 20,
        "execution_policy": "finite",
        "cleanup_worktrees": true,
        "max_depth": 1
    })
    .to_string();
    rusqlite::Connection::open(core.config.data_dir.join("orbyn.sqlite3"))
        .unwrap()
        .execute(
            "INSERT INTO project_preferences (project_id, key, value) VALUES (?1, 'crew_profile', ?2)",
            rusqlite::params![project_id, legacy_raw],
        )
        .unwrap();

    // 2. Loads cleanly as Continuous (never StoredDataDamaged) and preserves legacy chief_wake_ceiling.
    let profile = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(
        profile.execution_policy,
        Some(CrewExecutionPolicy::continuous())
    );
    assert_eq!(
        profile.effective_execution_policy().mode,
        CrewExecutionMode::Continuous
    );
    assert_eq!(profile.effective_chief_wake_ceiling(), 20);
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 20);

    // 3. Even with 20 prior turns recorded (the old finite admission limit), dispatch runs
    //    continuously through 25 steps and completes without pausing!
    let task_id = dispatch(&core, &parent_id, &profile, "legacy finite upgraded task");
    for _ in 0..20 {
        core.crew
            .channels
            .record_task_turn_started(&parent_id, &task_id);
    }
    assert_eq!(core.crew.channels.task_turns_used(&parent_id, &task_id), 20);
    core.drain_project_queues(&project_id).await;
    wait_for_driver_started(&driver, 1).await;
    wait_for_bot_state(&core, &parent_id, BotSessionState::Dormant, "Done").await;
    assert_eq!(driver.started(), 1);
    let bots = core.crew_thread_bots(&parent_id).unwrap();
    let builder = bots.bots.iter().find(|b| b.bot_id == "builder").unwrap();
    assert_ne!(builder.status_label, "Stopped · turn budget");
    assert_eq!(
        builder.last_summary.as_deref(),
        Some("usage steps complete")
    );

    // 4. Safety guardrail #4 (`chief_wake_ceiling`) remains strictly enforced.
    let mut with_ceiling = profile.clone();
    with_ceiling.chief_wake_ceiling = Some(5);
    core.crew_save_project_profile(&project_id, with_ceiling)
        .await
        .unwrap();
    assert_eq!(core.max_consecutive_wakes_for_project(&project_id), 5);

    // 5. Safety guardrail #1 (crash-loop `needs_person`) remains strictly enforced.
    let stamp = crate::crew::Stamper {
        crew_id: orbyn_contracts::CrewId::new(&parent_id).unwrap(),
        engine: orbyn_contracts::CrewToken::new("usage").unwrap(),
        member: orbyn_contracts::CrewMember::new("lead-01").unwrap(),
        now: crate::crew::tool::stamp_now().unwrap(),
    };
    let brief = stamp
        .brief(&json!({
            "kind": "implement",
            "outcome": "crash-loop check",
            "inputs": [],
            "files": [],
            "allowed_effects": ["read_repo"],
            "stop_when": ["done"],
            "budget": { "turns": 2, "minutes": 1 }
        }))
        .unwrap();
    let key = stamp
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-run", "kind": "command", "params": { "run": "true" }, "proves": "It runs." }],
                "protected_paths": []
            }),
            &brief.id,
        )
        .unwrap();
    let task = core
        .store
        .create_crew_task(&brief, &key, "run-crash-loop")
        .unwrap();
    core.store
        .add_crew_run(&task.id, &parent_id, "builder")
        .unwrap();
    core.store.move_crew_task(&task.id, "routed", None).unwrap();
    core.store
        .move_crew_task(&task.id, "running", None)
        .unwrap();
    let (held, _) = core
        .store
        .hold_crew_after_restart(&task.id, "already_resumed", json!({}), false)
        .unwrap()
        .expect("crash-loop task moves to needs_person");
    assert_eq!(held.state, "needs_person");

    core.runs.shutdown().await;
}
