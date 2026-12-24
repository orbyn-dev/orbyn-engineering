//! Phase 1 helper attribution, scoping, idempotency, compatibility, and H1 scrubbing replay tests.

use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewObject,
    CrewThreadMode, CrewWorkMode, EngineCapabilities, EngineTier, PermissionMode,
    ProjectCrewProfile, ProjectCrewProfileState,
};
use serde_json::json;
use tokio::sync::mpsc;

use super::fake::{self, stamper};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use crate::app::Core;
use crate::error::{CoreError, Result as CoreResult};
use crate::store::{Admission, NewThread};

pub(super) struct NativeAlphaDriver;

#[async_trait::async_trait]
impl EngineDriver for NativeAlphaDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "alpha".into(),
            name: "Alpha Native".into(),
            tier: EngineTier::Native,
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
            auth: Some(AuthState::LoggedIn),
            ..EngineProbe::default()
        }
    }

    async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }

    async fn start_run(&self, _: RunSpec, _: mpsc::Sender<EngineEvent>) -> CoreResult<RunHandle> {
        Err(CoreError::Invalid("alpha stub".into()))
    }
}

pub(super) fn open_core(dir: &std::path::Path) -> Arc<Core> {
    let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    let core = Arc::new(Core::open(config).unwrap());
    core.engines.register(Arc::new(NativeAlphaDriver));
    core
}

pub(super) fn setup_crew_worker(
    core: &Core,
    project_id: &str,
    lead_id: &str,
    label: &str,
    engine: &str,
    secret: &str,
) -> (String, String) {
    let st = stamper();
    let brief = st
        .brief(&json!({
            "kind": "implement",
            "outcome": format!("Task {label}."),
            "inputs": [],
            "files": [{ "path": format!("src/{label}/**"), "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."],
            "budget": { "turns": 20, "minutes": 30 }
        }))
        .unwrap();
    let key = st
        .answer_key(
            &json!({
                "checks": [{ "id": "chk", "kind": "command", "params": { "run": secret }, "proves": "It runs." }],
                "protected_paths": ["tests/**"]
            }),
            &brief.id,
        )
        .unwrap();
    let task = core
        .store
        .create_crew_task(&brief, &key, &format!("run-{label}"))
        .unwrap();
    core.store
        .add_crew_run(&task.id, lead_id, &format!("worker-{label}"))
        .unwrap();
    let decision = crate::crew::route(
        &crate::crew::RouteInput {
            brief: &brief,
            run_id: orbyn_contracts::CrewId::new(format!("run-{label}")).unwrap(),
            created_at: orbyn_contracts::CrewTimestamp::new("2026-11-12T09:00:00Z").unwrap(),
            role: None,
            lane: None,
            lane_keeps_lead: false,
            author_engine: None,
            lead_engine: None,
            default_engine: None,
            classes: None,
        },
        &[fake::engine(engine)],
        &crate::crew::RouterConfig::default(),
        &crate::crew::EvalHistory::default(),
    )
    .unwrap();
    core.store
        .add_crew_object(&task.id, &CrewObject::RouteDecision(decision))
        .unwrap();
    let wt = core
        .store
        .create_thread(NewThread {
            project_id: project_id.to_owned(),
            title: format!("worker-{label}"),
            engine: engine.to_owned(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    core.store
        .set_crew_worker(&task.id, &wt.id, "/repo", None)
        .unwrap();
    (task.id, wt.id)
}

pub(super) fn append_run_event(core: &Core, run_id: &str, event: AgUiEvent) {
    core.store.append_run_event(run_id, &event).unwrap();
}

pub(super) fn append_custom_thread_event(
    core: &Core,
    thread_id: &str,
    name: &str,
    value: serde_json::Value,
) {
    core.store
        .append_thread_event(
            thread_id,
            &AgUiEvent::Custom {
                name: name.to_owned(),
                value,
            },
        )
        .unwrap();
}

pub(super) fn start_active_run(core: &Core, thread_id: &str, prompt: &str) -> String {
    let run = core
        .store
        .admit_run(Admission {
            thread_id,
            prompt,
            actor: "crew",
        })
        .unwrap();
    core.store.mark_starting(&run.id).unwrap();
    core.store.mark_running(&run.id).unwrap();
    run.id
}

pub(super) fn bot_cfg(id: &str, name: &str, role: CrewBotRole, provider: &str) -> CrewBotConfig {
    CrewBotConfig {
        id: id.to_owned(),
        name: name.to_owned(),
        role,
        face_shape: BotFaceShape::Squircle,
        face_style: Default::default(),
        face_color: "#4F8EF7".to_owned(),
        provider: provider.to_owned(),
        model: "default".to_owned(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    }
}

pub(super) fn save_team_profile(core: &Core, project_id: &str, roster: Vec<CrewBotConfig>) {
    core.store
        .save_project_crew_profile(
            &ProjectCrewProfile {
                project_id: project_id.to_owned(),
                state: ProjectCrewProfileState::Ready,
                stale_reasons: Vec::new(),
                default_thread_mode: Some(CrewThreadMode::Team),
                chief_comms_mode: None,
                work_mode: CrewWorkMode::Isolated,
                max_parallel_bots: 4,
                turn_budget: 20,
                chief_wake_ceiling: None,
                execution_policy: None,
                cleanup_worktrees: true,
                max_depth: 1,
                checks: Vec::new(),
                detected_stack: Vec::new(),
                roster,
                updated_at: None,
                bot_sunglasses: Default::default(),
            },
            "test",
        )
        .unwrap();
}
