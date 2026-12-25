use std::sync::Arc;

use async_trait::async_trait;
use orbyn_contracts::{
    AuthState, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    EngineCapabilities, EngineTier, PermissionMode, ProjectCrewProfile, ProjectCrewProfileState,
};
use tokio::sync::mpsc;

use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use crate::app::Core;
use crate::error::{CoreError, Result as CoreResult};
use crate::store::{NewProject, NewThread};
use crate::testing::TempDir;

struct ModeStubDriver {
    id: &'static str,
    family: &'static str,
    modes: Vec<PermissionMode>,
}

#[async_trait]
impl EngineDriver for ModeStubDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: self.id.into(),
            name: self.id.into(),
            tier: EngineTier::Native,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: true,
                sandbox: true,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: self.modes.clone(),
                ..Default::default()
            },
        }
    }

    fn family(&self) -> String {
        self.family.to_owned()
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
        Err(CoreError::Invalid("stub".into()))
    }
}

#[tokio::test]
async fn coordinator_driver_mode_caps_codex_and_fx_only_in_ready_team_mode_with_writer_bot() {
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    let core = Arc::new(Core::open(config).unwrap());
    core.runs.ensure_crew_bound(&core);

    let project = core
        .store
        .add_project(NewProject {
            path: "/project",
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let parent = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "codex".into(),
            model: None,
            cwd: "/project".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let child = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Crew @build".into(),
            engine: "codex".into(),
            model: None,
            cwd: "/project".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();

    let codex = ModeStubDriver {
        id: "codex",
        family: "codex",
        modes: PermissionMode::ALL.to_vec(),
    };
    let fx = ModeStubDriver {
        id: "fx",
        family: "acp",
        modes: vec![
            PermissionMode::Supervised,
            PermissionMode::Auto,
            PermissionMode::FullAccess,
        ],
    };
    let claude = ModeStubDriver {
        id: "claude",
        family: "claude",
        modes: PermissionMode::ALL.to_vec(),
    };

    // 1. Unconfigured profile keeps FullAccess for Codex.
    assert_eq!(
        core.runs
            .coordinator_driver_mode(&parent, &codex, PermissionMode::FullAccess),
        PermissionMode::FullAccess
    );

    // 2. Ready Team mode + enabled Builder caps Codex & fx to Auto so actions stay gated,
    //    while leaving Claude and subagent child threads at FullAccess.
    let mut profile = ProjectCrewProfile {
        project_id: project.id.clone(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        max_parallel_bots: 2,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        roster: vec![CrewBotConfig {
            id: "build".into(),
            name: "Builder".into(),
            role: CrewBotRole::Builder,
            face_shape: BotFaceShape::Squircle,
            face_color: "#4F8EF7".into(),
            provider: "codex".into(),
            model: "default".into(),
            effort: BotEffort::High,
            worktree_isolated: true,
            ..Default::default()
        }],
        updated_at: None,
        bot_sunglasses: Default::default(),
    };
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();

    assert_eq!(
        core.runs
            .coordinator_driver_mode(&parent, &codex, PermissionMode::FullAccess),
        PermissionMode::Auto
    );
    assert_eq!(
        core.runs
            .coordinator_driver_mode(&parent, &fx, PermissionMode::FullAccess),
        PermissionMode::Auto
    );
    assert_eq!(
        core.runs
            .coordinator_driver_mode(&parent, &claude, PermissionMode::FullAccess),
        PermissionMode::FullAccess
    );
    assert_eq!(
        core.runs
            .coordinator_driver_mode(&child, &codex, PermissionMode::FullAccess),
        PermissionMode::FullAccess
    );

    // 3. No-Builder fallback keeps FullAccess.
    profile.roster[0].role = CrewBotRole::Reviewer;
    profile.roster[0].worktree_isolated = false;
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
    assert_eq!(
        core.runs
            .coordinator_driver_mode(&parent, &codex, PermissionMode::FullAccess),
        PermissionMode::FullAccess
    );

    // 4. Solo mode keeps FullAccess even with Builder enabled.
    profile.roster[0].role = CrewBotRole::Builder;
    profile.roster[0].worktree_isolated = true;
    profile.default_thread_mode = Some(CrewThreadMode::Solo);
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
    assert_eq!(
        core.runs
            .coordinator_driver_mode(&parent, &codex, PermissionMode::FullAccess),
        PermissionMode::FullAccess
    );

    core.runs.shutdown().await;
}
