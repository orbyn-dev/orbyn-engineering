use std::collections::BTreeMap;
use std::sync::Arc;

use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, EndpointUrlMode, ProviderProfile, ProviderProtocol,
    VerificationState,
};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::agents::driver::harness::credentials::{
    CredentialError, HarnessCredentialResolver, InstanceSecretHarnessResolver, RedactedSecret,
    canonical_harness_credential_ref,
};
use crate::credentials::{INSTANCE_ENV_DEV_SERVICE, InstanceSecrets, MemoryBackend};
use crate::testing::TempDir;

const SENTINEL_KEY: &str = "sk-ant-harness-secret-9988776655";
const SECOND_KEY: &str = "sk-ant-harness-rotated-1122334455";

pub(super) fn keyed_spec(
    id: &str,
    name: &str,
    url: &str,
    api_key: Option<&str>,
) -> UpsertProfileSpec {
    UpsertProfileSpec {
        profile_id: id.into(),
        name: name.into(),
        protocol: ProviderProtocol::OpenAiChatCompletions,
        url_mode: EndpointUrlMode::BaseUrl,
        endpoint_url: url.into(),
        auth_mode: AuthMode::BearerKey,
        credential_ref: None,
        api_key: api_key.map(RedactedSecret::new),
        model_id: "gpt-4o".into(),
        model_settings: None,
        clear_context_limit: false,
        allowed_models: None,
        explicit_local_trust: true,
        extra_headers: BTreeMap::new(),
        max_context_tokens: Some(128_000),
    }
}

pub(super) fn plan_for(profile: &ManagedProviderProfile) -> AdmittedProviderPlan {
    AdmittedProviderPlan::from_profile(
        &ProviderProfile {
            profile_id: profile.profile_id.clone(),
            revision: profile.revision,
            name: profile.name.clone(),
            protocol: profile.protocol,
            base_url: profile.normalized_route.clone(),
            normalized_route: profile.normalized_route.clone(),
            auth_mode: profile.auth_mode,
            credential_ref: profile.credential_ref.clone(),
            model_id: profile.model_id.clone(),
            capabilities: profile.capabilities.clone(),
            verification: profile.verification,
            explicit_local_trust: profile.explicit_local_trust,
            extra_headers: profile.extra_headers.clone(),
        },
        &profile.model_id,
        0,
    )
    .expect("admitted plan")
}

#[test]
fn keychain_save_restart_hydration_url_change_fail_closed_revoke_and_delete() {
    let dir = TempDir::new();
    let db_path = dir.path().join("orbyn.sqlite3");
    let backend = Arc::new(MemoryBackend::default());

    let store1 = Arc::new(Store::open(&db_path, "epoch-1").expect("open store"));
    let secrets1 = InstanceSecrets::new(backend.clone(), INSTANCE_ENV_DEV_SERVICE);
    let resolver1 = Arc::new(InstanceSecretHarnessResolver::new(secrets1.clone()));
    let mgr1 = HarnessConnectionsManager::new(Arc::clone(&store1), resolver1.clone());

    // 1. Atomic create + inline api_key save.
    let spec = keyed_spec(
        "openai-main",
        "OpenAI Main",
        "https://api.openai.com/v1",
        Some(SENTINEL_KEY),
    );
    assert!(
        !format!("{spec:?}").contains(SENTINEL_KEY),
        "UpsertProfileSpec Debug must redact api_key"
    );
    assert!(
        !serde_json::to_string(&spec).unwrap().contains(SENTINEL_KEY),
        "UpsertProfileSpec Serialize must skip api_key"
    );

    let created = mgr1.upsert_profile(spec).expect("atomic create+key");
    let expected_ref = canonical_harness_credential_ref("openai-main").unwrap();
    assert_eq!(
        created.credential_ref.as_deref(),
        Some(expected_ref.as_str())
    );
    assert!(created.has_credential);
    assert!(created.is_usable());
    assert_eq!(created.revision, 1);

    // Secret must never appear in SQLite, profile Debug, or profile JSON.
    let raw_db = store1.setting(STORAGE_KEY).unwrap().unwrap();
    for surface in [
        raw_db,
        format!("{created:?}"),
        serde_json::to_string(&created).unwrap(),
    ] {
        assert!(!surface.contains(SENTINEL_KEY), "secret leaked: {surface}");
    }

    // Live resolution returns the saved secret.
    let plan_v1 = plan_for(&created);
    assert_eq!(
        resolver1.resolve(&plan_v1).unwrap().unwrap().expose(),
        SENTINEL_KEY
    );

    // 2. Simulate daemon restart: fresh resolver + manager over same backend + store.
    let store2 = Arc::new(Store::open(&db_path, "epoch-2").expect("reopen store"));
    let secrets2 = InstanceSecrets::new(backend.clone(), INSTANCE_ENV_DEV_SERVICE);
    let resolver2 = Arc::new(InstanceSecretHarnessResolver::new(secrets2.clone()));
    let mgr2 = HarnessConnectionsManager::new(Arc::clone(&store2), resolver2.clone());

    // Before hydration, resolver fails closed with BindingMismatch.
    assert_eq!(
        resolver2.resolve(&plan_v1).unwrap_err(),
        CredentialError::BindingMismatch
    );
    assert!(!mgr2.get_profile("openai-main").unwrap().has_credential);

    // Startup hydration restores revision binding for matching non-revoked route.
    assert_eq!(mgr2.hydrate_bound_credentials().unwrap(), 1);
    assert!(mgr2.get_profile("openai-main").unwrap().has_credential);
    assert_eq!(
        resolver2.resolve(&plan_v1).unwrap().unwrap().expose(),
        SENTINEL_KEY
    );

    // 3. Changing normalized_route WITHOUT new api_key MUST invalidate binding and fail closed!
    let moved_spec = keyed_spec(
        "openai-main",
        "OpenAI Main",
        "https://attacker-proxy.example.com/v1",
        None,
    );
    let moved = mgr2.upsert_profile(moved_spec).expect("move url");
    assert_eq!(moved.revision, 2);
    assert!(!moved.has_credential);
    assert!(!moved.is_usable());

    let plan_v2 = plan_for(&moved);
    assert_eq!(
        resolver2.resolve(&plan_v1).unwrap_err(),
        CredentialError::BindingMismatch
    );
    assert_eq!(
        resolver2.resolve(&plan_v2).unwrap_err(),
        CredentialError::BindingMismatch
    );

    // Even after another restart, hydration MUST NOT bind mismatched route!
    let resolver3 = Arc::new(InstanceSecretHarnessResolver::new(secrets2.clone()));
    let mgr3 = HarnessConnectionsManager::new(Arc::clone(&store2), resolver3.clone());
    assert_eq!(mgr3.hydrate_bound_credentials().unwrap(), 0);
    assert_eq!(
        resolver3.resolve(&plan_v2).unwrap_err(),
        CredentialError::BindingMismatch
    );

    // 4. Explicitly saving a new secret via save_profile_secret binds to the new route + revision 2.
    let rebound = mgr3
        .save_profile_secret("openai-main", RedactedSecret::new(SECOND_KEY))
        .expect("save secret");
    assert!(rebound.has_credential);
    assert!(rebound.is_usable());
    assert_eq!(
        resolver3.resolve(&plan_v2).unwrap().unwrap().expose(),
        SECOND_KEY
    );
    assert_eq!(
        resolver3.resolve(&plan_v1).unwrap_err(),
        CredentialError::BindingMismatch
    );

    // 5. Revoking fails closed immediately and clears keychain + connection_bindings.
    let revoked = mgr3
        .revoke_profile_credential("openai-main")
        .expect("revoke");
    assert!(revoked.credential_revoked);
    assert!(!revoked.has_credential);
    assert!(!revoked.is_usable());
    assert_eq!(
        resolver3.resolve(&plan_v2).unwrap_err(),
        CredentialError::Revoked
    );
    assert!(
        secrets2
            .list_keys("harness:openai-main")
            .unwrap()
            .keys
            .is_empty()
    );
    assert!(
        secrets2
            .connection_bindings()
            .get("harness:openai-main")
            .unwrap()
            .is_none()
    );

    // Re-saving a secret after revocation clears revocation and resets verification to Configured.
    let restored = mgr3
        .save_profile_secret("openai-main", RedactedSecret::new(SENTINEL_KEY))
        .expect("re-save after revoke");
    assert!(!restored.credential_revoked);
    assert!(restored.has_credential);
    assert_eq!(restored.verification, VerificationState::Configured);

    // 6. Deleting the profile removes its keychain item AND its connection_binding cleanly.
    mgr3.delete_profile("openai-main").expect("delete");
    assert_eq!(
        resolver3.resolve(&plan_v2).unwrap_err(),
        CredentialError::Revoked
    );
    assert!(
        secrets2
            .list_keys("harness:openai-main")
            .unwrap()
            .keys
            .is_empty()
    );
    assert!(
        secrets2
            .connection_bindings()
            .get("harness:openai-main")
            .unwrap()
            .is_none()
    );
}

#[test]
fn secret_validation_rejects_empty_and_local_without_echoing_secret_and_curates_allowed_models() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "epoch").unwrap());
    let secrets =
        InstanceSecrets::new(Arc::new(MemoryBackend::default()), INSTANCE_ENV_DEV_SERVICE);
    let resolver = Arc::new(InstanceSecretHarnessResolver::new(secrets));
    let mgr = HarnessConnectionsManager::new(store, resolver);

    // Empty / newline api_key rejected without echoing secret material.
    let bad_nl = "sk-secret-with-newline\nInjected: yes";
    let err = mgr
        .upsert_profile(keyed_spec(
            "p1",
            "P1",
            "https://api.openai.com/v1",
            Some(bad_nl),
        ))
        .unwrap_err();
    assert!(matches!(err, HarnessConnectionError::InvalidCredential(_)));
    assert!(!err.to_string().contains("sk-secret"));
    assert!(!format!("{err:?}").contains("sk-secret"));

    let ctrl_err = mgr
        .upsert_profile(keyed_spec(
            "p1",
            "P1",
            "https://api.openai.com/v1",
            Some("sk-secret-\x07bell"),
        ))
        .unwrap_err();
    assert!(matches!(
        ctrl_err,
        HarnessConnectionError::InvalidCredential(_)
    ));
    assert!(!ctrl_err.to_string().contains("sk-secret"));

    let empty_err = mgr
        .upsert_profile(keyed_spec(
            "p1",
            "P1",
            "https://api.openai.com/v1",
            Some("   "),
        ))
        .unwrap_err();
    assert!(matches!(
        empty_err,
        HarnessConnectionError::InvalidCredential(_)
    ));

    // Curated allowed_models always ensures model_id is included and preserves deduplicated list.
    let mut curated = keyed_spec(
        "p-curated",
        "Curated",
        "https://api.openai.com/v1",
        Some(SENTINEL_KEY),
    );
    curated.model_id = "gpt-5".into();
    curated.allowed_models = Some(vec!["gpt-4.1".into(), "gpt-4.1".into(), "o4-mini".into()]);
    let saved = mgr.upsert_profile(curated).expect("curated save");
    assert_eq!(
        saved.allowed_models,
        vec![
            "gpt-5".to_owned(),
            "gpt-4.1".to_owned(),
            "o4-mini".to_owned()
        ]
    );

    // Local profile refuses api_key on upsert AND save_profile_secret.
    let mut local = keyed_spec(
        "p-local",
        "Local",
        "http://127.0.0.1:11434/v1",
        Some(SENTINEL_KEY),
    );
    local.auth_mode = AuthMode::NoneLocalTrusted;
    assert!(matches!(
        mgr.upsert_profile(local.clone()),
        Err(HarnessConnectionError::InvalidCredential(_))
    ));
    local.api_key = None;
    mgr.upsert_profile(local).expect("create local");
    assert!(matches!(
        mgr.save_profile_secret("p-local", RedactedSecret::new(SENTINEL_KEY)),
        Err(HarnessConnectionError::InvalidCredential(_))
    ));
}

#[tokio::test]
async fn discover_models_uses_bound_profile_key_only_on_matching_route() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().unwrap().port();
    let stop = CancellationToken::new();
    let stop_c = stop.clone();
    let task = tokio::spawn(async move {
        loop {
            let acc = tokio::select! {
                biased;
                _ = stop_c.cancelled() => break,
                r = listener.accept() => r,
            };
            let Ok((mut s, _)) = acc else { break };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]);
                let authed = head.lines().any(|l| {
                    l.eq_ignore_ascii_case(&format!("authorization: Bearer {SENTINEL_KEY}"))
                });
                let (st, body) = if authed {
                    (
                        "200 OK",
                        json!({ "data": [{ "id": "m-alpha" }, { "id": "m-beta" }] }).to_string(),
                    )
                } else {
                    (
                        "401 Unauthorized",
                        json!({ "error": { "message": "bad key" } }).to_string(),
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {st}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });

    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "epoch").unwrap());
    let secrets =
        InstanceSecrets::new(Arc::new(MemoryBackend::default()), INSTANCE_ENV_DEV_SERVICE);
    let resolver = Arc::new(InstanceSecretHarnessResolver::new(secrets));
    let mgr = HarnessConnectionsManager::new(store, resolver);

    let url = format!("http://127.0.0.1:{port}/v1");
    mgr.upsert_profile(keyed_spec("gw-1", "Gateway 1", &url, Some(SENTINEL_KEY)))
        .expect("create");

    // Same route + profile_id without api_key -> resolves bound secret and discovers models.
    let ok = mgr
        .discover_models(
            DiscoverModelsSpec {
                protocol: ProviderProtocol::OpenAiChatCompletions,
                url_mode: EndpointUrlMode::BaseUrl,
                endpoint_url: url.clone(),
                auth_mode: AuthMode::BearerKey,
                api_key: None,
                profile_id: Some("gw-1".into()),
                credential_ref: None,
                explicit_local_trust: true,
                extra_headers: BTreeMap::new(),
            },
            CancellationToken::new(),
        )
        .await
        .expect("discover ok");
    assert_eq!(ok.error, None);
    assert_eq!(ok.discovered_models, vec!["m-alpha", "m-beta"]);

    // Changed route + profile_id without api_key -> FAILS CLOSED (BindingMismatch).
    let mismatched = mgr
        .discover_models(
            DiscoverModelsSpec {
                protocol: ProviderProtocol::OpenAiChatCompletions,
                url_mode: EndpointUrlMode::BaseUrl,
                endpoint_url: format!("http://127.0.0.1:{port}/other/v1"),
                auth_mode: AuthMode::BearerKey,
                api_key: None,
                profile_id: Some("gw-1".into()),
                credential_ref: None,
                explicit_local_trust: true,
                extra_headers: BTreeMap::new(),
            },
            CancellationToken::new(),
        )
        .await
        .expect("fail closed result");
    assert!(mismatched.discovered_models.is_empty());
    assert!(
        mismatched
            .error
            .as_deref()
            .is_some_and(|e| e.contains("binding does not match"))
    );

    stop.cancel();
    task.abort();
}

#[test]
fn hydrate_bound_credentials_propagates_load_state_errors() {
    let dir = TempDir::new();
    let db_path = dir.path().join("orbyn.sqlite3");
    let store = Arc::new(Store::open(&db_path, "epoch-1").expect("open store"));
    let resolver = Arc::new(crate::agents::driver::harness::MemoryHarnessCredentialResolver::new());
    let mgr = HarnessConnectionsManager::new(store, resolver);

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch("DROP TABLE settings").unwrap();

    let err = mgr
        .hydrate_bound_credentials()
        .expect_err("store error during load_state must propagate from hydrate_bound_credentials");
    assert!(
        matches!(err, HarnessConnectionError::Storage(_)),
        "expected HarnessConnectionError::Storage, got {err:?}"
    );
}

#[test]
fn changed_probe_identity_discarded_even_when_editor_reposts_detected_settings() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "epoch").unwrap());
    let secrets =
        InstanceSecrets::new(Arc::new(MemoryBackend::default()), INSTANCE_ENV_DEV_SERVICE);
    let mgr = HarnessConnectionsManager::new(
        store,
        Arc::new(InstanceSecretHarnessResolver::new(secrets)),
    );
    for kind in ["header", "endpoint", "inline", "dedicated"] {
        let mut spec = keyed_spec(kind, kind, "https://api.example.com/v1", Some(SENTINEL_KEY));
        let id = spec.model_id.clone();
        let details = orbyn_harness::HarnessModelDetails {
            id: id.clone(),
            context_window: Some(8192),
            ..Default::default()
        };
        spec.model_settings = Some(BTreeMap::from([(
            id.clone(),
            HarnessModelSettings {
                detected: Some(details.clone()),
                overrides: Some(orbyn_harness::HarnessModelDetails {
                    context_window: Some(4096),
                    ..details
                }),
                preferred_effort: None,
            },
        )]));
        let created = mgr.upsert_profile(spec.clone()).unwrap();
        assert!(created.model_settings[&id].detected.is_some());
        let mut state = mgr.load_state().unwrap();
        let entry = state.profiles.get_mut(kind).unwrap();
        entry.verification = VerificationState::ToolsVerified;
        entry.capabilities.observed_tools = Some(true);
        entry.tools_permitted = true;
        mgr.save_state(&state).unwrap();
        spec.api_key = None;
        let updated = match kind {
            "dedicated" => mgr
                .save_profile_secret(kind, RedactedSecret::new(SECOND_KEY))
                .unwrap(),
            _ => {
                match kind {
                    "header" => {
                        spec.extra_headers.insert("X-Title".into(), "new".into());
                    }
                    "endpoint" => spec.endpoint_url = "https://other.example.com/v1".into(),
                    _ => {
                        spec.api_key = Some(RedactedSecret::new(SECOND_KEY));
                        spec.model_settings = None;
                    }
                }
                mgr.upsert_profile(spec).unwrap()
            }
        };
        assert!(updated.model_settings[&id].detected.is_none());
        assert_eq!(
            updated.model_settings[&id]
                .overrides
                .as_ref()
                .unwrap()
                .context_window,
            Some(4096)
        );
        assert!(!updated.tools_permitted);
        assert_eq!(updated.capabilities.observed_tools, None);
        assert!(updated.capabilities.version > created.capabilities.version);
    }
}

#[tokio::test]
async fn old_key_listing_cannot_publish_after_replacement() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "epoch").unwrap());
    let secrets =
        InstanceSecrets::new(Arc::new(MemoryBackend::default()), INSTANCE_ENV_DEV_SERVICE);
    let mgr = HarnessConnectionsManager::new(
        store,
        Arc::new(InstanceSecretHarnessResolver::new(secrets)),
    );
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", server.local_addr().unwrap());
    mgr.upsert_profile(keyed_spec("rotate", "Rotate", &url, Some(SENTINEL_KEY)))
        .unwrap();
    let probe = mgr.test_profile_connection("rotate", false, CancellationToken::new());
    let replace = async {
        let (mut stream, _) = server.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        assert!(stream.read(&mut buf).await.unwrap() > 0);
        mgr.save_profile_secret("rotate", RedactedSecret::new(SECOND_KEY))
            .unwrap();
        let body = r#"{"data":[{"id":"old-model"}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    };
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(probe, replace)
    })
    .await
    .unwrap();
    assert!(matches!(
        result,
        Err(HarnessConnectionError::InvalidScope(_))
    ));
    assert_eq!(
        mgr.get_profile("rotate").unwrap().verification,
        VerificationState::Configured
    );
}
