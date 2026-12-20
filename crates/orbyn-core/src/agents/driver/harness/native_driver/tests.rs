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
    assert_eq!(desc.name, "Orbyn Harness (Read-only Beta)");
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
    assert_eq!(probe.version.as_deref(), Some("read-only beta"));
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
fn engine_manager_disabled_by_default_and_leaves_builtins_untouched() {
    assert!(EngineConfig::default().harness_readonly_beta.is_none());

    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).expect("core opens");

    assert!(
        core.engines.driver(ORBYN_HARNESS_ENGINE_ID).is_err(),
        "orbyn-harness must not be registered by default"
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
    assert_eq!(desc.name, "Orbyn Harness (Read-only Beta)");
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
