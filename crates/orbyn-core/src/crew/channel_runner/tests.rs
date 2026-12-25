mod continuity_replay;
mod delegation;
mod dispatch_intent;
mod drain_failures;
mod e2_stall;
mod execution_policy;
mod goal_outcome;
mod goals;
mod handoff;
mod owner_recovery;
mod parallel;
mod policy_read;
mod prompts;
mod recursion;
mod retire;
mod reuse_effort;
mod reuse_recovery;
mod review_gate;
mod run_ended_fence;
mod session_plan_sync;
mod solo_mode;
mod stall;
mod wake_batches;
mod wake_ceiling;
mod wake_observation;
mod wake_observation_safety;
mod wake_parent;
mod wake_settlement;
mod wake_suppression;
mod worker_brief;
mod workflows;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, BotFaceShape, BotSessionState, CrewBotConfig, CrewBotRole,
    CrewExecutionPolicy, CrewThreadMode, CrewWorkMode, EngineCapabilities, EngineTier, ModelInfo,
    PermissionMode, ProjectCrewProfile, ProjectCrewProfileState,
};
use tokio::sync::mpsc;

use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use crate::app::Core;
use crate::error::{CoreError, Result as CoreResult};
pub(super) use crate::store::{NewProject, NewThread};
pub(super) use crate::testing::TempDir;

struct StubDriver {
    id: String,
    family: Option<String>,
    models: Vec<ModelInfo>,
}

pub(super) fn stub_descriptor(id: &str, name: &str) -> EngineDescriptor {
    EngineDescriptor {
        id: id.to_owned(),
        name: name.to_owned(),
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

pub(super) fn stub_probe() -> EngineProbe {
    EngineProbe {
        path: std::env::current_exe().ok(),
        version: Some("1.0.0".into()),
        auth: Some(AuthState::NotApplicable),
        ..EngineProbe::default()
    }
}

pub(super) fn empty_models() -> CoreResult<Option<ModelCatalog>> {
    Ok(Some(ModelCatalog::engine(Vec::new())))
}

#[async_trait]
impl EngineDriver for StubDriver {
    fn descriptor(&self) -> EngineDescriptor {
        stub_descriptor(&self.id, &self.id)
    }

    fn family(&self) -> String {
        self.family.clone().unwrap_or_else(|| self.id.clone())
    }

    async fn probe(&self) -> EngineProbe {
        stub_probe()
    }

    async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(self.models.clone())))
    }

    async fn start_run(&self, _: RunSpec, _: mpsc::Sender<EngineEvent>) -> CoreResult<RunHandle> {
        Err(CoreError::Invalid("unexpected run start".into()))
    }
}

pub(super) fn test_core_config(dir: &TempDir) -> CoreConfig {
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    config
}

pub(super) fn core_with_driver(dir: &TempDir, driver: Arc<dyn EngineDriver>) -> Arc<Core> {
    let core = Arc::new(Core::open(test_core_config(dir)).unwrap());
    core.engines.register(driver);
    core.runs.ensure_crew_bound(&core);
    core
}

pub(super) async fn setup_workspace_project_thread(
    core: &Core,
    dir: &TempDir,
    title: &str,
    engine: &str,
) -> (orbyn_contracts::Project, orbyn_contracts::Thread) {
    let library = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(library.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    add_project_and_thread(core, dir, "project", "project", false, title, engine)
}

pub(super) fn stub_core(dir: &TempDir, models: Vec<ModelInfo>) -> Arc<Core> {
    let core = Arc::new(Core::open(test_core_config(dir)).unwrap());
    register_stub_engine(&core, "alpha", models);
    core.runs.ensure_crew_bound(&core);
    core
}

pub(super) fn add_project_and_thread(
    core: &Core,
    dir: &TempDir,
    subdir: &str,
    name: &str,
    is_git: bool,
    title: &str,
    engine: &str,
) -> (orbyn_contracts::Project, orbyn_contracts::Thread) {
    let project_dir = dir.path().join(subdir);
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name,
            is_git,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: title.into(),
            engine: engine.into(),
            model: None,
            cwd: project_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    (project, thread)
}

pub(super) fn add_project_with_worker(
    core: &Core,
    dir: &TempDir,
    subdir: &str,
    name: &str,
    worker_title: &str,
    relation: &str,
) -> (String, String, String) {
    let (project, parent) =
        add_project_and_thread(core, dir, subdir, name, false, "chief", "alpha");
    let worker = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: worker_title.into(),
            engine: "alpha".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some(relation.into()),
            scratch: false,
        })
        .unwrap();
    (project.id, parent.id, worker.id)
}

pub(super) fn cos_binding(
    project_id: &str,
    thread_id: &str,
    run_id: &str,
) -> crate::tools::mcp::McpBinding {
    crate::tools::mcp::McpBinding {
        scope: crate::governance::approvals::RunScope {
            run_id: run_id.to_owned(),
            thread_id: thread_id.to_owned(),
            project_id: project_id.to_owned(),
            engine: "alpha".into(),
            family: "alpha".into(),
            mode: PermissionMode::FullAccess,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    }
}

pub(super) fn register_stub_engine(core: &Core, id: &str, models: Vec<ModelInfo>) {
    register_stub_family(core, id, None, models);
}

pub(super) fn register_stub_family(
    core: &Core,
    id: &str,
    family: Option<&str>,
    models: Vec<ModelInfo>,
) {
    core.engines.register(Arc::new(StubDriver {
        id: id.to_owned(),
        family: family.map(str::to_owned),
        models,
    }));
}

pub(super) fn test_bot(effort: BotEffort) -> CrewBotConfig {
    CrewBotConfig {
        id: "builder".into(),
        name: "Builder".into(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_style: Default::default(),
        face_color: "#4F8EF7".into(),
        provider: "alpha".into(),
        model: "default".into(),
        effort,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    }
}

pub(super) fn test_profile(project_id: &str, bot: CrewBotConfig) -> ProjectCrewProfile {
    ProjectCrewProfile {
        project_id: project_id.to_owned(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        roster: vec![bot],
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: Some(CrewExecutionPolicy::continuous()),
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        updated_at: None,
        bot_sunglasses: Default::default(),
    }
}

pub(super) async fn wait_until<T>(
    attempts: usize,
    pause: Duration,
    mut check: impl FnMut() -> Option<T>,
) -> Option<T> {
    for _ in 0..attempts {
        if let Some(value) = check() {
            return Some(value);
        }
        tokio::time::sleep(pause).await;
    }
    None
}

pub(super) async fn wait_for_drained_failures(
    core: &Arc<Core>,
    thread_id: &str,
    expected_outcomes: usize,
) -> (usize, Option<String>) {
    let mut last_seen = String::new();
    // Generous: the engine turn starts on a background task, and a loaded machine can
    // take well over two seconds to fail it.
    wait_until(3000, Duration::from_millis(10), || {
        let bots = core.crew_thread_bots(thread_id).unwrap();
        let events = core.store.events_after(thread_id, 0, 100).unwrap();
        let active = {
            let reg = core.crew.channel_runs.lock().unwrap();
            reg.active_by_child.keys().cloned().collect::<Vec<_>>()
        };
        let children: Vec<_> = active
            .iter()
            .map(|id| {
                (
                    id.clone(),
                    core.store.thread(id).ok().map(|t| {
                        (
                            t.active_run.as_ref().map(|r| r.id.clone()),
                            t.active_run.as_ref().map(|r| r.state),
                        )
                    }),
                    core.store.list_queue(id).map(|q| {
                        q.into_iter()
                            .map(|m| (m.id, m.held, m.prompt.chars().take(40).collect::<String>()))
                            .collect::<Vec<_>>()
                    }),
                )
            })
            .collect();
        last_seen = format!(
            "bots={:?} active={:?} events={:?} children={:?}",
            bots.bots
                .iter()
                .map(|b| (&b.bot_id, b.state, b.queue_depth, &b.last_error))
                .collect::<Vec<_>>(),
            active,
            events
                .iter()
                .filter_map(|row| match &row.event {
                    AgUiEvent::Custom { name, value } =>
                        Some((name.clone(), value.get("status").cloned())),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            children,
        );
        let failed_count = events
            .iter()
            .filter(|row| {
                matches!(
                    &row.event,
                    AgUiEvent::Custom { name, value }
                        if name == "crew.bot_result" && value["status"] == "Failed"
                )
            })
            .count();
        if let Some(bot) = bots.bots.iter().find(|b| b.bot_id == "builder")
            && bot.state == BotSessionState::Dormant
            && bot.queue_depth == 0
            && failed_count >= expected_outcomes
        {
            Some((failed_count, bot.last_error.clone()))
        } else {
            None
        }
    })
    .await
    .unwrap_or_else(|| {
        panic!("queued items remained stranded on thread '{thread_id}': {last_seen}");
    })
}
