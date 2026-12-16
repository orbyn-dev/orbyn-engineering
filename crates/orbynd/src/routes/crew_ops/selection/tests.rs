//! HTTP route tests for per-bot Crew selection records: v2 save, live-list validation, legacy
//! fallback, ambiguity display, 404s and Person/local-only enforcement.

use std::sync::Arc;

use async_trait::async_trait;
use orbyn_contracts::{
    AuthState, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
    EngineCapabilities, EngineTier, ModelInfo, ModelOption, ModelOptionValue, PermissionMode,
    ProjectCrewProfile, ProjectCrewProfileState,
};
use orbyn_core::CoreError;
use orbyn_core::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use orbyn_core::store::NewProject;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::routes::fixture;

fn value(id: &str, default: bool) -> ModelOptionValue {
    ModelOptionValue {
        id: id.into(),
        label: id.into(),
        default,
        description: None,
    }
}

fn option(id: &str, values: &[(&str, bool)]) -> ModelOption {
    ModelOption {
        id: id.into(),
        label: id.into(),
        values: values
            .iter()
            .map(|(id, default)| value(id, *default))
            .collect(),
    }
}

fn model(id: &str, default: bool, efforts: &[(&str, bool)], tiers: &[(&str, bool)]) -> ModelInfo {
    let mut options = vec![option("effort", efforts)];
    if !tiers.is_empty() {
        options.push(option("service_tier", tiers));
    }
    ModelInfo {
        id: id.into(),
        label: id.into(),
        description: None,
        is_default: default,
        custom: false,
        options,
        input_modalities: vec!["text".into()],
        upgrade: None,
    }
}

fn models() -> Vec<ModelInfo> {
    vec![
        model(
            "alpha-big",
            true,
            &[("low", false), ("high", false)],
            &[("default", true), ("priority", false)],
        ),
        model("alpha-small", false, &[("low", true)], &[]),
    ]
}

struct AlphaDriver {
    models: Vec<ModelInfo>,
}

#[async_trait]
impl EngineDriver for AlphaDriver {
    fn descriptor(&self) -> EngineDescriptor {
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

    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: std::env::current_exe().ok(),
            version: Some("1.0.0".into()),
            auth: Some(AuthState::NotApplicable),
            ..EngineProbe::default()
        }
    }

    async fn models(&self) -> orbyn_core::Result<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(self.models.clone())))
    }

    async fn start_run(
        &self,
        _: RunSpec,
        _: mpsc::Sender<EngineEvent>,
    ) -> orbyn_core::Result<RunHandle> {
        Err(CoreError::Invalid("unexpected run start".into()))
    }
}

fn serve(remote: bool) -> fixture::Served {
    let inner = fixture::serve_configured(
        "orbynd-crew-selection",
        remote,
        fixture::person_access("person-key"),
        "token",
        |dir, config| {
            config.crew_preview = true;
            config.crew_confine_workers = false;
            config.engines.lookup_latest = false;
            config.engines.known_engine_ids = Some(Vec::new());
            config.engines.claude_program = dir.join("no-claude").to_string_lossy().into_owned();
            config.engines.codex_program = dir.join("no-codex").to_string_lossy().into_owned();
        },
    );
    inner
        .core
        .engines
        .register(Arc::new(AlphaDriver { models: models() }));
    inner
}

fn bot(provider: &str, model: &str, effort: BotEffort) -> CrewBotConfig {
    CrewBotConfig {
        id: "chief".into(),
        name: "Chief".into(),
        role: CrewBotRole::Architect,
        face_shape: BotFaceShape::Diamond,
        face_color: String::new(),
        provider: provider.into(),
        model: model.into(),
        effort,
        worktree_isolated: false,
        enabled: true,
    }
}

fn add_project(inner: &fixture::Served, bot: CrewBotConfig) -> String {
    let path = inner.dir.join("project");
    std::fs::create_dir_all(&path).unwrap();
    let path = path.to_string_lossy().into_owned();
    let project = inner
        .core
        .store
        .add_project(NewProject {
            path: &path,
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let profile = ProjectCrewProfile {
        project_id: project.id.clone(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        work_mode: CrewWorkMode::Isolated,
        roster: vec![bot],
        max_parallel_bots: 4,
        turn_budget: 20,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        updated_at: None,
    };
    inner
        .core
        .store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
    project.id
}

fn url(project: &str, bot_id: &str) -> String {
    format!("/api/crew/projects/{project}/bots/{bot_id}/selection")
}

fn body(model: &str, effort: Option<&str>, options: &[(&str, &str)], version: u32) -> Value {
    let options: serde_json::Map<String, Value> = options
        .iter()
        .map(|(key, value)| ((*key).to_owned(), json!(value)))
        .collect();
    json!({
        "selection": {
            "version": version,
            "provider": "alpha",
            "model": model,
            "effort": effort.map(|id| json!({ "id": id, "label": id })),
            "options": options,
            "identity": { "model": model, "config_generation": 0 },
        }
    })
}

async fn call(
    inner: &fixture::Served,
    method: &str,
    path: &str,
    payload: Option<Value>,
    person: bool,
) -> (u16, Value) {
    let (status, body, _) = inner
        .call_raw(
            method,
            path,
            payload,
            Some("token"),
            person.then_some("person-key"),
            None,
        )
        .await;
    (status, body)
}

#[tokio::test]
async fn a_v2_record_roundtrips_and_delete_falls_back_to_the_mirrored_legacy_fields() {
    let inner = serve(false);
    let project = add_project(&inner, bot("alpha", "default", BotEffort::Default));
    let path = url(&project, "chief");

    let (status, view) = call(&inner, "GET", &path, None, false).await;
    assert_eq!(status, 200, "{view}");
    assert!(view["record"].is_null(), "{view}");
    assert_eq!(view["resolved"]["provider"], "alpha");
    assert!(view["resolved"]["model"].is_null(), "{view}");
    assert_eq!(view["resolved"]["from_record"], false);
    assert_eq!(view["resolved"]["ambiguous"], false);

    let (status, view) = call(
        &inner,
        "PUT",
        &path,
        Some(body(
            "alpha-big",
            Some("high"),
            &[("service_tier", "priority")],
            2,
        )),
        true,
    )
    .await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["record"]["version"], 2);
    assert_eq!(view["record"]["provider"], "alpha");
    assert_eq!(view["record"]["model"], "alpha-big");
    assert_eq!(view["record"]["effort"]["id"], "high");
    assert_eq!(view["record"]["options"]["service_tier"], "priority");
    assert_eq!(view["resolved"]["provider"], "alpha");
    assert_eq!(view["resolved"]["model"], "alpha-big");
    assert_eq!(view["resolved"]["effort"], "high");
    assert_eq!(view["resolved"]["options"]["service_tier"], "priority");
    assert_eq!(view["resolved"]["from_record"], true);
    assert_eq!(view["resolved"]["ambiguous"], false);

    // Reload: the record and resolution are read back from the store and the live list.
    let (status, again) = call(&inner, "GET", &path, None, false).await;
    assert_eq!(status, 200, "{again}");
    assert_eq!(again["record"], view["record"]);
    assert_eq!(again["resolved"], view["resolved"]);

    // The legacy fields beside the record mirror the choice for older readers and rollback.
    let profile = inner
        .core
        .store
        .project_crew_profile(&project)
        .unwrap()
        .unwrap();
    let mirrored = &profile.roster[0];
    assert_eq!(mirrored.provider, "alpha");
    assert_eq!(mirrored.model, "alpha-big");
    assert_eq!(mirrored.effort, BotEffort::High);

    let (status, cleared) = call(&inner, "DELETE", &path, None, true).await;
    assert_eq!(status, 200, "{cleared}");
    assert!(cleared["record"].is_null(), "{cleared}");
    assert_eq!(cleared["resolved"]["from_record"], false);
    assert_eq!(cleared["resolved"]["model"], "alpha-big");
    assert_eq!(cleared["resolved"]["effort"], "high");
    assert_eq!(cleared["resolved"]["ambiguous"], false);
}

#[tokio::test]
async fn unsupported_values_are_refused_with_the_offered_values_and_change_nothing() {
    let inner = serve(false);
    let project = add_project(&inner, bot("alpha", "alpha-big", BotEffort::High));
    let path = url(&project, "chief");
    let unchanged = |inner: &fixture::Served| {
        let profile = inner
            .core
            .store
            .project_crew_profile(&project)
            .unwrap()
            .unwrap();
        let bot = profile.roster[0].clone();
        assert_eq!(
            (bot.model.as_str(), bot.effort),
            ("alpha-big", BotEffort::High)
        );
    };

    let (status, refused) = call(
        &inner,
        "PUT",
        &path,
        Some(body("alpha-big", Some("max"), &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 422, "{refused}");
    assert_eq!(refused["code"], "unsupported_option");
    let message = refused["message"].as_str().unwrap();
    assert!(message.contains("does not offer effort 'max'"), "{message}");
    assert!(message.contains("low, high"), "{message}");
    unchanged(&inner);

    let (status, refused) = call(
        &inner,
        "PUT",
        &path,
        Some(body("ghost-model", None, &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 422, "{refused}");
    assert_eq!(refused["code"], "unsupported_option");
    let message = refused["message"].as_str().unwrap();
    assert!(message.contains("ghost-model"), "{message}");
    assert!(message.contains("alpha-big, alpha-small"), "{message}");

    let (status, refused) = call(
        &inner,
        "PUT",
        &path,
        Some(body("alpha-big", None, &[("service_tier", "ultra")], 2)),
        true,
    )
    .await;
    assert_eq!(status, 422, "{refused}");
    assert_eq!(refused["code"], "unsupported_option");
    let message = refused["message"].as_str().unwrap();
    assert!(
        message.contains("does not offer ultra for service_tier"),
        "{message}"
    );
    assert!(message.contains("default, priority"), "{message}");

    let (status, refused) = call(
        &inner,
        "PUT",
        &path,
        Some(body("alpha-big", None, &[], 1)),
        true,
    )
    .await;
    assert_eq!(status, 400, "{refused}");
    assert_eq!(refused["code"], "invalid_input");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("version must be 2")
    );

    let (status, refused) = call(
        &inner,
        "PUT",
        "/api/crew/projects/no-such-project/bots/chief/selection",
        Some(body("alpha-big", None, &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 404, "{refused}");
    assert_eq!(refused["code"], "not_found");
    let (status, refused) = call(
        &inner,
        "PUT",
        &url(&project, "no-such-bot"),
        Some(body("alpha-big", None, &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 404, "{refused}");
    assert_eq!(refused["code"], "not_found");
    let (status, view) = call(&inner, "GET", &path, None, false).await;
    assert_eq!(status, 200, "{view}");
    assert!(
        view["record"].is_null(),
        "no refusal saved a record: {view}"
    );
}

#[tokio::test]
async fn an_ambiguous_legacy_bot_shows_needs_choice_until_a_v2_record_replaces_it() {
    let inner = serve(false);
    // Extra high has no unique match in [low, high]: the legacy label is kept and no effort is sent.
    let project = add_project(&inner, bot("alpha", "alpha-big", BotEffort::ExtraHigh));
    let path = url(&project, "chief");

    let (status, view) = call(&inner, "GET", &path, None, false).await;
    assert_eq!(status, 200, "{view}");
    assert!(view["record"].is_null(), "{view}");
    assert_eq!(view["resolved"]["ambiguous"], true, "{view}");
    assert_eq!(view["resolved"]["legacy_original"], "Extra high", "{view}");
    assert!(
        view["resolved"]["effort"].is_null(),
        "no effort is sent: {view}"
    );
    assert_eq!(view["resolved"]["from_record"], false);

    let (status, view) = call(
        &inner,
        "PUT",
        &path,
        Some(body("alpha-big", Some("high"), &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["resolved"]["ambiguous"], false);
    assert_eq!(view["resolved"]["effort"], "high");
    assert_eq!(view["resolved"]["from_record"], true);
    assert!(view["resolved"].get("legacy_original").is_none(), "{view}");

    let (status, cleared) = call(&inner, "DELETE", &path, None, true).await;
    assert_eq!(status, 200, "{cleared}");
    assert!(cleared["record"].is_null());
    assert_eq!(cleared["resolved"]["from_record"], false);
    assert_eq!(cleared["resolved"]["effort"], "high");
    assert_eq!(cleared["resolved"]["ambiguous"], false);
}

#[tokio::test]
async fn reads_are_local_and_writes_need_the_person_key_and_this_computer() {
    let inner = serve(false);
    let project = add_project(&inner, bot("alpha", "alpha-big", BotEffort::High));
    let path = url(&project, "chief");

    // A read needs only the service token.
    let (status, _) = call(&inner, "GET", &path, None, false).await;
    assert_eq!(status, 200);
    // A write without the person key is refused, and one with it succeeds.
    let (status, refused) = call(
        &inner,
        "PUT",
        &path,
        Some(body("alpha-big", Some("low"), &[], 2)),
        false,
    )
    .await;
    assert_eq!(status, 403, "{refused}");
    let (status, _) = call(&inner, "DELETE", &path, None, false).await;
    assert_eq!(status, 403);

    // On a remote service the same person-keyed write is refused as local-only.
    let remote = serve(true);
    let remote_project = add_project(&remote, bot("alpha", "alpha-big", BotEffort::High));
    let remote_path = url(&remote_project, "chief");
    let (status, read) = call(&remote, "GET", &remote_path, None, false).await;
    assert_eq!(status, 200, "a remote viewer reads: {read}");
    let (status, refused) = call(
        &remote,
        "PUT",
        &remote_path,
        Some(body("alpha-big", Some("low"), &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 403, "{refused}");
    assert_eq!(refused["code"], "local_only");
    let (status, refused) = call(&remote, "DELETE", &remote_path, None, true).await;
    assert_eq!(status, 403, "{refused}");
    assert_eq!(refused["code"], "local_only");
}

#[tokio::test]
async fn the_global_default_roster_roundtrips_and_mirrors_its_legacy_fields() {
    let inner = serve(false);
    let mut settings = inner.core.crew_global_settings().unwrap();
    settings.default_roster = vec![bot("alpha", "alpha-big", BotEffort::High)];
    inner.core.crew_save_global_settings(&settings).unwrap();
    let path = "/api/crew/settings/default-roster/bots/chief/selection";

    let (status, view) = call(&inner, "GET", path, None, false).await;
    assert_eq!(status, 200, "{view}");
    assert!(view["record"].is_null(), "{view}");
    assert_eq!(view["resolved"]["provider"], "alpha");
    assert_eq!(view["resolved"]["model"], "alpha-big");
    assert_eq!(view["resolved"]["effort"], "high");
    assert_eq!(view["resolved"]["from_record"], false);

    let (status, view) = call(
        &inner,
        "PUT",
        path,
        Some(body(
            "alpha-big",
            Some("low"),
            &[("service_tier", "priority")],
            2,
        )),
        true,
    )
    .await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["record"]["version"], 2);
    assert_eq!(view["resolved"]["effort"], "low");
    assert_eq!(view["resolved"]["options"]["service_tier"], "priority");
    assert_eq!(view["resolved"]["from_record"], true);
    let settings = inner.core.crew_global_settings().unwrap();
    let mirrored = &settings.default_roster[0];
    assert_eq!(mirrored.provider, "alpha");
    assert_eq!(mirrored.model, "alpha-big");
    assert_eq!(mirrored.effort, BotEffort::Low);

    let (status, refined) = call(
        &inner,
        "PUT",
        path,
        Some(body("alpha-big", Some("max"), &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 422, "{refined}");
    assert_eq!(refined["code"], "unsupported_option");
    assert!(refined["message"].as_str().unwrap().contains("low, high"));

    let (status, cleared) = call(&inner, "DELETE", path, None, true).await;
    assert_eq!(status, 200, "{cleared}");
    assert!(cleared["record"].is_null());
    assert_eq!(cleared["resolved"]["effort"], "low");
    assert_eq!(cleared["resolved"]["from_record"], false);

    let (status, refused) = call(
        &inner,
        "PUT",
        path,
        Some(body("alpha-big", Some("high"), &[], 2)),
        false,
    )
    .await;
    assert_eq!(status, 403, "{refused}");
    let (status, refused) = call(
        &inner,
        "GET",
        "/api/crew/settings/default-roster/bots/no-such-bot/selection",
        None,
        false,
    )
    .await;
    assert_eq!(status, 404, "{refused}");

    let remote = serve(true);
    let mut remote_settings = remote.core.crew_global_settings().unwrap();
    remote_settings.default_roster = vec![bot("alpha", "alpha-big", BotEffort::High)];
    remote
        .core
        .crew_save_global_settings(&remote_settings)
        .unwrap();
    let (status, refused) = call(
        &remote,
        "PUT",
        path,
        Some(body("alpha-big", Some("low"), &[], 2)),
        true,
    )
    .await;
    assert_eq!(status, 403, "{refused}");
    assert_eq!(refused["code"], "local_only");
}
