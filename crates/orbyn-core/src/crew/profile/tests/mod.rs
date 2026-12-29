mod effort;
mod execution_policy;
mod prober;
mod store_and_reviewer;
mod wake_ceiling;

use std::sync::Arc;

use orbyn_contracts::{
    AuthState, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, EngineCapabilities,
    EngineCrewRole, EngineModels, EngineStatus, EngineTier, InstallerKind, ModelInfo, ModelOption,
    ModelOptionValue, VersionSupport,
};

use crate::store::Store;
use crate::testing::TempDir;

pub(super) fn open_project(dir: &TempDir) -> (Arc<Store>, String) {
    let store = Arc::new(Store::open(&dir.path().join("state.db"), "test-epoch").unwrap());
    let project = store
        .add_project(crate::store::NewProject {
            path: &dir.path().to_string_lossy(),
            name: "Demo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    (store, project.id)
}

pub(super) fn codex_bot() -> CrewBotConfig {
    CrewBotConfig {
        id: "builder".to_owned(),
        name: "Builder".to_owned(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_style: Default::default(),
        face_color: "#4F8EF7".to_owned(),
        provider: "codex".to_owned(),
        model: "default".to_owned(),
        effort: BotEffort::Medium,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    }
}

pub(super) fn fake_engine(
    id: &str,
    installed: bool,
    auth: AuthState,
    managed: bool,
) -> EngineStatus {
    EngineStatus {
        id: id.to_owned(),
        name: id.to_owned(),
        tier: EngineTier::Native,
        capabilities: EngineCapabilities {
            streaming: true,
            approvals: managed,
            resume: true,
            mcp: true,
            sandbox: true,
            managed,
            skill_delivery: Vec::new(),
            permission_modes: Vec::new(),
            ..Default::default()
        },
        installed,
        path: installed.then(|| format!("/usr/bin/{id}")),
        version: installed.then(|| "1.0.0".to_owned()),
        auth,
        installer: InstallerKind::Npm,
        latest: None,
        support: VersionSupport::Tested,
        compatibility: None,
        update_command: None,
        manual_hint: None,
        sign_in_command: None,
        updating: false,
        problem: None,
        inherited_credentials: Vec::new(),
        endpoint_origin: None,
        instance_of: None,
        accent: None,
        account: None,
        start_issue: None,
        crew_role: EngineCrewRole::Any,
        crew_role_reason: None,
    }
}

pub(super) fn fake_catalog(engine: &str, models: Vec<ModelInfo>) -> EngineModels {
    EngineModels {
        engine: engine.to_owned(),
        source: "engine".to_owned(),
        models,
        error: None,
        checked_at: "2026-01-01T00:00:00Z".to_owned(),
        fallback: false,
        options: Vec::new(),
        agents: Vec::new(),
        output_styles: Vec::new(),
        output_style: None,
        favorites: Vec::new(),
        remembered: None,
    }
}

pub(super) fn fake_model(id: &str, label: &str, is_default: bool) -> ModelInfo {
    ModelInfo {
        id: id.to_owned(),
        label: label.to_owned(),
        description: None,
        is_default,
        custom: false,
        options: Vec::new(),
        input_modalities: Vec::new(),
        context_window: None,
        supports_tools: None,
        upgrade: None,
    }
}

pub(super) fn fake_option(id: &str, values: &[(&str, bool)]) -> ModelOption {
    ModelOption {
        id: id.to_owned(),
        label: id.to_owned(),
        values: values
            .iter()
            .map(|(value_id, default)| ModelOptionValue {
                id: (*value_id).to_owned(),
                label: (*value_id).to_owned(),
                default: *default,
                description: None,
            })
            .collect(),
    }
}

pub(super) fn fake_model_with_options(
    id: &str,
    label: &str,
    is_default: bool,
    options: Vec<ModelOption>,
) -> ModelInfo {
    ModelInfo {
        options,
        ..fake_model(id, label, is_default)
    }
}
