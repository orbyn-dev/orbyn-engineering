use std::sync::Arc;

use orbyn_contracts::{AuthState, ReadinessStageStatus, ReadinessStep};
use orbyn_harness::AuthMode;
use serde_json::json;

use super::super::{ORBYN_HARNESS_ENGINE_ID, OrbynHarnessDriver};
use super::upsert_spec;
use crate::agents::driver::EngineDriver;
use crate::agents::driver::harness::connections::HarnessConnectionsManager;
use crate::agents::driver::harness::credentials::InstanceSecretHarnessResolver;
use crate::agents::providers::readiness::provider_readiness_with;
use crate::credentials::{INSTANCE_ENV_DEV_SERVICE, InstanceSecrets, MemoryBackend};
use crate::store::Store;
use crate::testing::TempDir;

#[tokio::test]
async fn honest_probe_reports_logged_out_without_usable_profiles_and_logged_in_once_configured() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "epoch").unwrap());
    let secrets =
        InstanceSecrets::new(Arc::new(MemoryBackend::default()), INSTANCE_ENV_DEV_SERVICE);
    let resolver = Arc::new(InstanceSecretHarnessResolver::new(secrets));
    let mgr = Arc::new(HarnessConnectionsManager::new(
        Arc::clone(&store),
        resolver.clone(),
    ));
    let driver = OrbynHarnessDriver::with_connections(store, Arc::clone(&mgr), resolver, None)
        .expect("driver");

    // 1. 0 profiles -> LoggedOut with clear setup note, and readiness fails Authenticated (not Ready!).
    let p0 = driver.probe().await;
    assert_eq!(p0.auth, Some(AuthState::LoggedOut));
    assert_eq!(
        p0.problem.as_deref(),
        Some("Add an API key or local endpoint in Settings › Orbyn Harness")
    );
    let status: orbyn_contracts::EngineStatus = serde_json::from_value(json!({
        "id": ORBYN_HARNESS_ENGINE_ID,
        "name": "Orbyn Harness",
        "tier": "native",
        "capabilities": {
            "streaming": true, "approvals": true, "resume": true, "mcp": true,
            "sandbox": false, "managed": false, "skill_delivery": [],
            "steer": false, "fork": false, "revert": false,
            "permission_modes": orbyn_contracts::PermissionMode::ALL,
        },
        "installed": true,
        "path": "orbyn-harness",
        "version": "native",
        "auth": "logged_out",
        "installer": "unknown",
        "latest": null,
        "support": "tested",
        "update_command": null,
        "manual_hint": null,
        "sign_in_command": null,
        "updating": false,
        "problem": p0.problem,
    }))
    .expect("engine status");
    let report = provider_readiness_with(&status, None, None, 0, "local", "2026-12-24T00:00:00Z");
    let step = |s: ReadinessStep| report.stages.iter().find(|r| r.step == s).unwrap();
    assert_eq!(
        step(ReadinessStep::RuntimeInstalled).status,
        ReadinessStageStatus::Ready
    );
    assert_eq!(
        step(ReadinessStep::RuntimeReachable).status,
        ReadinessStageStatus::Ready
    );
    assert_eq!(
        step(ReadinessStep::Authenticated).status,
        ReadinessStageStatus::Failed
    );
    assert_eq!(
        step(ReadinessStep::Authenticated).detail.as_deref(),
        Some("Add an API key or local endpoint in Settings › Orbyn Harness")
    );

    // 2. Keyed profile WITHOUT saved secret -> still LoggedOut!
    mgr.upsert_profile(upsert_spec(
        "openai-no-key",
        "OpenAI No Key",
        "https://api.openai.com/v1",
        AuthMode::BearerKey,
        None,
        "gpt-4o",
        None,
    ))
    .unwrap();
    assert_eq!(driver.probe().await.auth, Some(AuthState::LoggedOut));

    // 3. Save secret -> now usable -> LoggedIn with problem: None!
    mgr.save_profile_secret(
        "openai-no-key",
        crate::agents::driver::harness::credentials::RedactedSecret::new("sk-live-key-123"),
    )
    .unwrap();
    let p_ready = driver.probe().await;
    assert_eq!(p_ready.auth, Some(AuthState::LoggedIn));
    assert!(p_ready.problem.is_none());

    // 4. Revoke -> back to LoggedOut!
    mgr.revoke_profile_credential("openai-no-key").unwrap();
    assert_eq!(driver.probe().await.auth, Some(AuthState::LoggedOut));

    // 5. Local loopback profile -> LoggedIn!
    mgr.upsert_profile(upsert_spec(
        "ollama",
        "Ollama Local",
        "http://127.0.0.1:11434/v1",
        AuthMode::NoneLocalTrusted,
        None,
        "qwen2.5-coder:7b",
        None,
    ))
    .unwrap();
    let p_local = driver.probe().await;
    assert_eq!(p_local.auth, Some(AuthState::LoggedIn));
    assert!(p_local.problem.is_none());
}
