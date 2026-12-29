use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{AuthState, CustomEngine, EngineTier};
use orbyn_harness::ProviderValidationError;

use super::{
    ORBYN_HARNESS_ENGINE_ID, OrbynHarnessConfig, OrbynHarnessDriver, read_file_tool_definition,
};
use crate::Core;
use crate::agents::driver::EngineDriver;
use crate::agents::engines::EngineConfig;
use crate::app::CoreConfig;
use crate::testing::TempDir;

#[test]
fn rejects_non_loopback_http_https_malformed_and_empty_model() {
    let remote_http =
        OrbynHarnessConfig::new("http://example.com:8080/v1/chat/completions", "local-model");
    assert_eq!(
        remote_http.validate(),
        Err(ProviderValidationError::InsecureRemoteEndpoint)
    );

    let remote_https =
        OrbynHarnessConfig::new("https://api.openai.com/v1/chat/completions", "local-model");
    assert_eq!(
        remote_https.validate(),
        Err(ProviderValidationError::UntrustedNoKeyAuth)
    );

    let malformed = OrbynHarnessConfig::new("not-a-url", "local-model");
    assert_eq!(
        malformed.validate(),
        Err(ProviderValidationError::MalformedUrl)
    );

    let empty_model = OrbynHarnessConfig::new("http://127.0.0.1:8080/v1/chat/completions", "   ");
    assert_eq!(
        empty_model.validate(),
        Err(ProviderValidationError::EmptyModelId)
    );

    let valid = OrbynHarnessConfig::new("http://127.0.0.1:11434/v1/chat/completions", "qwen-local");
    let profile = valid.validate().expect("loopback endpoint validates");
    assert_eq!(profile.profile_id, ORBYN_HARNESS_ENGINE_ID);
    assert_eq!(
        profile.normalized_route,
        "http://127.0.0.1:11434/v1/chat/completions"
    );
    assert!(profile.explicit_local_trust);
    assert!(profile.capabilities.tools_verified(profile.verification));
}

#[tokio::test]
async fn descriptor_probe_models_and_tools_are_honest_readonly_beta() {
    let dir = TempDir::new();
    let store =
        Arc::new(crate::store::Store::open(&dir.path().join("orbyn.sqlite3"), "test").unwrap());
    let cfg = OrbynHarnessConfig::new("http://127.0.0.1:18080/v1/chat/completions", "beta-model");
    let driver = OrbynHarnessDriver::new(cfg, store).expect("valid driver");

    let desc = driver.descriptor();
    assert_eq!(desc.id, ORBYN_HARNESS_ENGINE_ID);
    assert_eq!(desc.name, "Orbyn Harness (Read-only)");
    assert_eq!(desc.tier, EngineTier::Native);
    assert!(desc.capabilities.streaming);
    assert!(!desc.capabilities.mcp);
    assert!(!desc.capabilities.steer);
    assert!(!desc.capabilities.approvals);
    assert!(!desc.capabilities.resume);
    assert!(!driver.supports_writing());

    let checkout = Path::new("/tmp/fake-checkout");
    assert_eq!(
        driver.start_dir(Path::new("/tmp"), checkout, None),
        Some(checkout.to_path_buf())
    );

    let probe = driver.probe().await;
    assert!(probe.path.is_some());
    assert_eq!(probe.version.as_deref(), Some("read-only"));
    assert_eq!(probe.auth, Some(AuthState::NotApplicable));
    assert!(probe.problem.is_none());

    let catalog = driver
        .models()
        .await
        .expect("models ok")
        .expect("models present");
    assert_eq!(catalog.models.len(), 1);
    assert_eq!(catalog.models[0].id, "beta-model");
    assert_eq!(catalog.models[0].supports_tools, Some(true));

    let tool = read_file_tool_definition();
    assert_eq!(tool.name, "read_file");
}

#[test]
fn engine_manager_opt_out_disables_harness_and_leaves_builtins_untouched() {
    assert!(EngineConfig::default().harness_readonly_beta.is_none());

    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.harness_beta = false;
    let core = Core::open(config).expect("core opens");

    assert!(
        core.engines.driver(ORBYN_HARNESS_ENGINE_ID).is_err(),
        "orbyn-harness must not be registered when opted out"
    );
    assert!(core.engines.driver("claude").is_ok());
    assert!(core.engines.driver("codex").is_ok());
}

#[test]
fn engine_manager_never_overwrites_custom_engine_id_collision() {
    let dir = TempDir::new();
    let data_dir = dir.path().join("data");

    // Pre-populate a user-defined custom engine that already uses "orbyn-harness".
    {
        let mut init_cfg = CoreConfig::new(data_dir.clone(), "http://127.0.0.1:1".into());
        init_cfg.engines.lookup_latest = false;
        let core = Core::open(init_cfg).expect("init core opens");
        core.store
            .save_custom_engine(
                &CustomEngine {
                    id: ORBYN_HARNESS_ENGINE_ID.into(),
                    name: "User Custom Harness".into(),
                    tier: EngineTier::Acp,
                    target: "custom-harness-bin".into(),
                    args: vec!["--acp".into()],
                },
                "test",
            )
            .expect("custom engine saved");
    }

    // Reopen Core with harness_readonly_beta enabled: custom engine must win!
    let mut beta_cfg = CoreConfig::new(data_dir, "http://127.0.0.1:1".into());
    beta_cfg.engines.lookup_latest = false;
    beta_cfg.engines.harness_readonly_beta = Some(OrbynHarnessConfig::new(
        "http://127.0.0.1:18080/v1/chat/completions",
        "beta-model",
    ));
    let core = Core::open(beta_cfg).expect("beta core opens");

    let resolved = core
        .engines
        .driver(ORBYN_HARNESS_ENGINE_ID)
        .expect("custom engine resolves");
    let desc = resolved.descriptor();
    assert_eq!(desc.id, ORBYN_HARNESS_ENGINE_ID);
    assert_eq!(
        desc.name, "User Custom Harness",
        "built-in beta driver must never overwrite a user custom engine with the same id"
    );
    assert_eq!(desc.tier, EngineTier::Acp);

    // Existing built-ins remain completely untouched.
    assert_eq!(
        core.engines.driver("claude").unwrap().descriptor().id,
        "claude"
    );
    assert_eq!(
        core.engines.driver("codex").unwrap().descriptor().id,
        "codex"
    );
}

#[test]
fn engine_manager_registers_readonly_beta_when_opted_in_without_collision() {
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.harness_coding_mode = false;
    config.engines.harness_readonly_beta = Some(OrbynHarnessConfig::new(
        "http://127.0.0.1:18080/v1/chat/completions",
        "beta-model",
    ));
    let core = Core::open(config).expect("core opens");

    let resolved = core
        .engines
        .driver(ORBYN_HARNESS_ENGINE_ID)
        .expect("orbyn-harness resolves");
    let desc = resolved.descriptor();
    assert_eq!(desc.id, ORBYN_HARNESS_ENGINE_ID);
    assert_eq!(desc.name, "Orbyn Harness (Read-only)");
    assert_eq!(desc.tier, EngineTier::Native);
    assert!(!resolved.supports_writing());

    // Existing built-ins remain completely untouched.
    assert_eq!(
        core.engines.driver("claude").unwrap().descriptor().id,
        "claude"
    );
    assert_eq!(
        core.engines.driver("codex").unwrap().descriptor().id,
        "codex"
    );
}

#[test]
fn engine_manager_registers_harness_by_default_without_local_endpoint() {
    let defaults = EngineConfig::default();
    assert!(defaults.harness_beta);
    assert!(defaults.harness_coding_mode);
    assert!(defaults.harness_crew_delegation.is_some());
    assert!(!defaults.harness_scripted_test);

    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).expect("core opens with default harness");

    let resolved = core
        .engines
        .driver(ORBYN_HARNESS_ENGINE_ID)
        .expect("orbyn-harness resolves by default");
    let desc = resolved.descriptor();
    assert_eq!(desc.id, ORBYN_HARNESS_ENGINE_ID);
    assert_eq!(desc.name, "Orbyn Harness");
    assert_eq!(desc.tier, EngineTier::Native);
    assert!(desc.capabilities.approvals);
    assert!(desc.capabilities.managed);
}

pub(super) fn local_profile_spec(
    id: &str,
    url: &str,
    model: &str,
) -> crate::agents::driver::harness::connections::UpsertProfileSpec {
    crate::agents::driver::harness::connections::UpsertProfileSpec {
        profile_id: id.into(),
        name: format!("Profile {id}"),
        protocol: orbyn_harness::ProviderProtocol::OpenAiChatCompletions,
        url_mode: orbyn_harness::EndpointUrlMode::BaseUrl,
        endpoint_url: url.into(),
        auth_mode: orbyn_harness::AuthMode::NoneLocalTrusted,
        credential_ref: None,
        api_key: None,
        model_id: model.into(),
        model_settings: None,
        clear_context_limit: false,
        allowed_models: None,
        explicit_local_trust: true,
        extra_headers: std::collections::BTreeMap::new(),
        max_context_tokens: Some(32_000),
    }
}

pub(super) fn test_run_spec(
    thread_id: &str,
    resume: Option<String>,
    model: Option<String>,
) -> crate::agents::driver::RunSpec {
    use std::path::PathBuf;
    crate::agents::driver::RunSpec {
        run_id: "r1".into(),
        thread_id: thread_id.into(),
        cwd: PathBuf::from("/tmp"),
        checkout: PathBuf::from("/tmp"),
        library: PathBuf::from("/tmp"),
        local_skills: None,
        prompt: "hi".into(),
        user_prompt: "hi".into(),
        context: String::new(),
        kind: crate::agents::driver::RunKind::Turn,
        mode: orbyn_contracts::PermissionMode::Supervised,
        model,
        effort: None,
        options: std::collections::BTreeMap::new(),
        resume,
        mcp_url: None,
        server_url: None,
        run_dir: PathBuf::from("/tmp"),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
        forge_identity: None,
    }
}

#[test]
fn routing_session_binding_and_revocation_fail_closed() {
    use super::routing::{decode_session_binding, encode_session_binding, resolve_admitted_route};
    use crate::agents::driver::harness::connections::{EffectiveScope, HarnessConnectionsManager};
    use crate::agents::driver::harness::credentials::MemoryHarnessCredentialResolver;

    let dir = TempDir::new();
    let store =
        Arc::new(crate::store::Store::open(&dir.path().join("orbyn.sqlite3"), "test").unwrap());
    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    let mgr = Arc::new(HarnessConnectionsManager::new(
        Arc::clone(&store),
        creds.clone(),
    ));

    let mut global = local_profile_spec("p1", "http://127.0.0.1:18081", "m-global");
    global.allowed_models = Some(vec!["vendor/model:8b".into()]);
    mgr.upsert_profile(global).expect("p1");
    mgr.set_scope_selection(EffectiveScope::Global, Some("p1".into()), None)
        .expect("global sel");

    let ro_policy = super::coding::CodingModePolicy::evaluate(
        false,
        &test_run_spec("t-missing", None, None),
        &[],
        crate::agents::driver::harness::verify_cmd::HostConfinementCapability::Unsupported {
            reason: "test".into(),
        },
    );
    let spec = test_run_spec("t-missing", None, None);
    let admitted = resolve_admitted_route(
        &spec,
        &store,
        Some(&mgr),
        creds.clone(),
        None,
        &ro_policy,
        &[],
        false,
    )
    .expect("initial admission succeeds");
    assert_eq!(
        (
            admitted.plan.profile_id.as_str(),
            admitted.plan.revision,
            admitted.plan.requested_model.as_str()
        ),
        ("p1", 1, "m-global")
    );

    let encoded = encode_session_binding(&admitted.plan).expect("encoded");
    let decoded = decode_session_binding(&encoded).expect("decoded");
    assert_eq!((decoded.profile_id.as_str(), decoded.revision), ("p1", 1));

    let mut legacy = mgr.get_profile("p1").unwrap();
    legacy.allowed_models.clear();
    assert!(legacy.allows_model("m-global"));
    assert!(!legacy.allows_model("m-other"));

    let denied = |model: Option<&str>, session: Option<String>| {
        let run = test_run_spec("t-missing", session, model.map(str::to_owned));
        resolve_admitted_route(
            &run,
            &store,
            Some(&mgr),
            creds.clone(),
            None,
            &ro_policy,
            &[],
            false,
        )
        .is_err()
    };
    assert!(!denied(Some("vendor/model:8b"), None));
    assert!(!denied(Some("vendor/model:8b"), Some(encoded.clone())));
    for model in [
        "p1:",
        ":m-global",
        "missing:m-global",
        "p1:m-other",
        "m-other",
        "p1:M-global",
    ] {
        assert!(denied(Some(model), None), "{model}");
    }
    assert!(denied(None, Some(encoded.replace("m-global", "removed"))));
    assert!(denied(Some("m-other"), Some(encoded.clone())));

    // A resumed chat keeps its saved account ahead of project settings.
    mgr.upsert_profile(local_profile_spec(
        "p2",
        "http://127.0.0.1:18083",
        "m-project",
    ))
    .unwrap();
    mgr.set_scope_selection(
        EffectiveScope::Project {
            project_id: "project".into(),
        },
        Some("p2".into()),
        None,
    )
    .unwrap();
    let voice = |model: Option<&str>, session: Option<&str>| {
        super::routing::resolve_chat_profile(&mgr, "project", model, session, None)
            .map(|(profile, model, _)| (profile.profile_id, model))
    };
    assert_eq!(voice(None, None), Some(("p2".into(), "m-project".into())));
    assert_eq!(
        voice(None, Some(&encoded)),
        Some(("p1".into(), "m-global".into()))
    );
    assert_eq!(
        voice(Some("p2:m-project"), Some(&encoded)),
        Some(("p2".into(), "m-project".into()))
    );
    assert_eq!(voice(Some("m-project"), None), voice(None, None));
    for invalid in ["p2:", ":m-project", "missing:m-project", "not-allowed"] {
        assert_eq!(voice(Some(invalid), None), None);
    }
    assert_eq!(voice(None, Some("orbyn-harness:v99:corrupt")), None);

    // Editing endpoint bumps revision to 2 -> existing session MUST fail closed!
    let edited = mgr
        .upsert_profile(local_profile_spec(
            "p1",
            "http://127.0.0.1:18082",
            "m-global",
        ))
        .expect("edit p1");
    assert_eq!(edited.revision, 2);
    assert_eq!(voice(None, Some(&encoded)), None);
    assert_eq!(voice(Some("p1:m-global"), Some(&encoded)), None);
    let err = resolve_admitted_route(
        &test_run_spec("t-missing", Some(encoded), None),
        &store,
        Some(&mgr),
        creds.clone(),
        None,
        &ro_policy,
        &[],
        false,
    )
    .err()
    .expect("endpoint change must fail closed");
    assert!(err.to_string().contains("rebind required"), "{err}");

    // Revoking profile and malformed harness bindings MUST fail closed.
    mgr.revoke_profile_credential("p1").expect("revoke");
    assert_eq!(voice(Some("p1:m-global"), None), None);
    let rev_err = resolve_admitted_route(
        &spec,
        &store,
        Some(&mgr),
        creds.clone(),
        None,
        &ro_policy,
        &[],
        false,
    )
    .err()
    .expect("revoked profile must fail closed");
    assert!(rev_err.to_string().contains("revoked"), "{rev_err}");

    let bad_bind = resolve_admitted_route(
        &test_run_spec("t-missing", Some("orbyn-harness:v99:corrupt".into()), None),
        &store,
        Some(&mgr),
        creds,
        None,
        &ro_policy,
        &[],
        false,
    )
    .err()
    .expect("malformed binding must fail closed");
    assert!(
        bad_bind.to_string().contains("rebind required"),
        "{bad_bind}"
    );
}

#[test]
fn routing_scope_precedence_global_project_crew_and_thread_override() {
    use super::routing::resolve_admitted_route;
    use crate::agents::driver::harness::connections::{EffectiveScope, HarnessConnectionsManager};
    use crate::agents::driver::harness::credentials::MemoryHarnessCredentialResolver;
    use crate::store::{NewProject, NewThread};

    let dir = TempDir::new();
    let store =
        Arc::new(crate::store::Store::open(&dir.path().join("orbyn.sqlite3"), "test").unwrap());
    let project = store
        .add_project(NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "t".into(),
            engine: ORBYN_HARNESS_ENGINE_ID.into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    let mgr = Arc::new(HarnessConnectionsManager::new(
        Arc::clone(&store),
        creds.clone(),
    ));

    for (id, port, model) in [
        ("p-glob", 18101, "m-glob"),
        ("p-proj", 18102, "m-proj"),
        ("p-crew", 18103, "m-crew"),
        ("p-thr", 18104, "m-thr"),
    ] {
        let mut profile = local_profile_spec(id, &format!("http://127.0.0.1:{port}"), model);
        if id == "p-thr" {
            profile.allowed_models = Some(vec!["vendor/M:override".into()]);
        }
        mgr.upsert_profile(profile).unwrap();
    }

    let resolve = |model: Option<&str>, crew: Option<&str>, preset: Option<&str>| {
        let mut s = test_run_spec(&thread.id, None, model.map(str::to_owned));
        s.crew_task = crew.map(str::to_owned);
        if let Some(p) = preset {
            s.options.insert("worker_preset".into(), p.into());
        }
        let ro_policy = super::coding::CodingModePolicy::evaluate(
            false,
            &s,
            &[],
            crate::agents::driver::harness::verify_cmd::HostConfinementCapability::Unsupported {
                reason: "test".into(),
            },
        );
        let r = resolve_admitted_route(
            &s,
            &store,
            Some(&mgr),
            creds.clone(),
            None,
            &ro_policy,
            &[],
            false,
        )
        .unwrap();
        (r.plan.profile_id, r.plan.requested_model)
    };

    mgr.set_scope_selection(EffectiveScope::Global, Some("p-glob".into()), None)
        .unwrap();
    assert_eq!(
        resolve(None, None, None),
        ("p-glob".into(), "m-glob".into())
    );

    mgr.set_scope_selection(
        EffectiveScope::Project {
            project_id: project.id.clone(),
        },
        Some("p-proj".into()),
        None,
    )
    .unwrap();
    assert_eq!(
        resolve(None, None, None),
        ("p-proj".into(), "m-proj".into())
    );

    mgr.set_scope_selection(
        EffectiveScope::CrewWorker {
            project_id: project.id,
            worker_preset: "reviewer".into(),
        },
        Some("p-crew".into()),
        None,
    )
    .unwrap();
    assert_eq!(
        resolve(None, Some("task-1"), Some("reviewer")),
        ("p-crew".into(), "m-crew".into())
    );
    assert_eq!(
        resolve(
            Some("p-thr:vendor/M:override"),
            Some("task-1"),
            Some("reviewer")
        ),
        ("p-thr".into(), "vendor/M:override".into())
    );
}
