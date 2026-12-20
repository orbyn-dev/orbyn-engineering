//! Explicit finite/continuous execution policy: the usage driver, legacy finite reads and
//! finite pause/continue behavior.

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
    CrewExecutionPolicy, CrewGlobalSettings, CrewThreadMode, EXECUTION_POLICY_VERSION,
    EngineCapabilities, EngineTier, PermissionMode, ProjectCrewProfile, RunState,
    ThreadPostRequest, ThreadRouteTarget, WorkspaceSetup,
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

pub(super) fn continue_task(
    core: &Arc<Core>,
    parent: &str,
    project_id: &str,
    profile: &ProjectCrewProfile,
    task_id: &str,
) {
    let request = ThreadPostRequest {
        project_id: project_id.to_owned(),
        text: "continue".into(),
        mode: Some(CrewThreadMode::Team),
        reply_to_task_id: None,
        run_solo_once: false,
        estimated_files: None,
        requires_new_test: false,
        target_bot_id: None,
    };
    let decision = core
        .crew
        .channels
        .post(parent, &request, profile, &CrewGlobalSettings::default())
        .unwrap();
    assert_eq!(decision.llm_routing_calls, 0);
    assert_eq!(
        decision.target,
        ThreadRouteTarget::Continue {
            task_id: task_id.to_owned(),
            bot_id: "builder".to_owned(),
        }
    );
    assert_eq!(core.crew.channels.task_turns_used(parent, task_id), 0);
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
    pub(super) turn_budget_hit: bool,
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
                    turn_budget_hit: run.turn_budget_hit,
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
async fn new_project_defaults_continuous_while_explicit_finite_stays_finite() {
    let dir = TempDir::new();
    let (core, project_id, _parent_id) = setup(&dir).await;
    // The usage provider must be installed for a Ready profile save; no run is started here.
    let driver = Arc::new(UsageDriver::new(Vec::new()));
    register_usage_driver(&core, &driver);

    // No stored profile: the read resolves to the unconfigured new-profile default, continuous.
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

    // A save that omits execution_policy on a brand-new project inherits continuous v1.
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

    // An explicit finite choice stays finite.
    let mut finite = test_profile(&project_id, usage_bot());
    finite.execution_policy = Some(CrewExecutionPolicy::default());
    let saved = core
        .crew_save_project_profile(&project_id, finite)
        .await
        .unwrap();
    assert_eq!(saved.execution_policy, Some(CrewExecutionPolicy::default()));
    assert_eq!(
        saved.effective_execution_policy().mode,
        CrewExecutionMode::Finite
    );
}

#[tokio::test]
async fn legacy_profile_without_policy_reads_finite_and_pauses_at_its_window() {
    let dir = TempDir::new();
    let (core, project_id, parent_id) = setup(&dir).await;
    let driver = Arc::new(UsageDriver::new(vec![
        RunPlan::steps(25),
        RunPlan::steps(5),
    ]));
    register_usage_driver(&core, &driver);

    // A stored legacy record (no execution_policy) with turn_budget 20 reads as finite v1.
    let legacy = legacy_ready_profile(&project_id);
    assert_eq!(legacy.execution_policy, None);
    core.store
        .save_project_crew_profile(&legacy, "test")
        .unwrap();
    let profile = core.crew_project_profile(&project_id).await.unwrap();
    assert_eq!(profile.turn_budget, 20);
    assert_eq!(profile.execution_policy, None);
    assert_eq!(profile.policy_read().saved_policy, None);
    assert_eq!(
        profile.effective_execution_policy().mode,
        CrewExecutionMode::Finite
    );

    // 25 usage reports cross the saved 20-step window and pause at it.
    let task_id = dispatch(&core, &parent_id, &profile, "finite 20-step window");
    core.drain_project_queues(&project_id).await;
    wait_for_bot_state(
        &core,
        &parent_id,
        BotSessionState::Paused,
        "Stopped · turn budget",
    )
    .await;
    assert_eq!(driver.started(), 1);

    // `continue` resets the window once and the next finite launch completes inside it.
    continue_task(&core, &parent_id, &project_id, &profile, &task_id);
    assert_eq!(
        core.crew
            .bot_drain
            .snapshot(&parent_id, "builder")
            .unwrap()
            .state,
        BotSessionState::Queued
    );
    core.drain_project_queues(&project_id).await;
    wait_for_bot_state(&core, &parent_id, BotSessionState::Dormant, "Done").await;
    assert_eq!(driver.started(), 2);
    let bots = core.crew_thread_bots(&parent_id).unwrap();
    let builder = bots.bots.iter().find(|b| b.bot_id == "builder").unwrap();
    assert_eq!(
        builder.last_summary.as_deref(),
        Some("usage steps complete")
    );

    core.runs.shutdown().await;
}
