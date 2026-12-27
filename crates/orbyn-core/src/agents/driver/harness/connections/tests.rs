use std::collections::BTreeMap;
use std::sync::Arc;

use orbyn_harness::{
    AuthMode, CustomEndpointError, EndpointUrlMode, ProviderProtocol, ProviderValidationError,
    VerificationState,
};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::agents::driver::harness::credentials::{
    CredentialError, MemoryHarnessCredentialResolver,
};
use crate::testing::TempDir;

fn open_mgr(dir: &TempDir) -> HarnessConnectionsManager {
    let store =
        Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "test-epoch").expect("open store"));
    HarnessConnectionsManager::new(store, Arc::new(MemoryHarnessCredentialResolver::new()))
}

fn local_spec(id: &str, name: &str, url: &str) -> UpsertProfileSpec {
    UpsertProfileSpec {
        profile_id: id.into(),
        name: name.into(),
        protocol: ProviderProtocol::OpenAiChatCompletions,
        url_mode: EndpointUrlMode::BaseUrl,
        endpoint_url: url.into(),
        auth_mode: AuthMode::NoneLocalTrusted,
        credential_ref: None,
        api_key: None,
        model_id: "local-manual-model".into(),
        model_settings: None,
        clear_context_limit: false,
        allowed_models: None,
        explicit_local_trust: true,
        extra_headers: BTreeMap::new(),
        max_context_tokens: Some(32_768),
    }
}

struct MockProbeServer {
    addr: std::net::SocketAddr,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl MockProbeServer {
    async fn start<F>(handler: F) -> Self
    where
        F: Fn(&str, &str) -> (&'static str, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (handler, stop) = (Arc::new(handler), CancellationToken::new());
        let stop_c = stop.clone();
        let task = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    biased;
                    _ = stop_c.cancelled() => break,
                    res = listener.accept() => res,
                };
                let Ok((mut stream, _)) = accepted else { break };
                let h = Arc::clone(&handler);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let mut parts = req.lines().next().unwrap_or("").split_whitespace();
                    let (st, body) = h(parts.next().unwrap_or("GET"), parts.next().unwrap_or("/"));
                    let resp = format!(
                        "HTTP/1.1 {st}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        Self { addr, stop, task }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }
}

impl Drop for MockProbeServer {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

#[test]
fn rejects_duplicate_names_and_unsafe_specs() {
    let dir = TempDir::new();
    let mgr = open_mgr(&dir);

    let first = mgr
        .upsert_profile(local_spec("p1", "Local Ollama", "http://127.0.0.1:11434"))
        .expect("create");
    assert_eq!(first.revision, 1);
    assert!(first.is_local_loopback);
    assert_eq!(first.verification, VerificationState::Configured);

    assert_eq!(
        mgr.upsert_profile(local_spec("p2", " local OLLAMA ", "http://127.0.0.1:11435")),
        Err(HarnessConnectionError::DuplicateName {
            name: "local OLLAMA".into(),
            existing_profile_id: "p1".into(),
        })
    );

    let mut meta = local_spec("p1", "Local Ollama", "http://127.0.0.1:11434");
    meta.model_id = "qwen-2.5".into();
    let updated = mgr.upsert_profile(meta).expect("update metadata");
    assert_eq!(
        (updated.revision, updated.model_id.as_str()),
        (1, "qwen-2.5")
    );

    let mut insecure = local_spec("p3", "Remote HTTP", "http://example.com/v1");
    insecure.auth_mode = AuthMode::BearerKey;
    insecure.credential_ref = Some("inst/KEY".into());
    assert!(matches!(
        mgr.upsert_profile(insecure),
        Err(HarnessConnectionError::InvalidEndpoint(
            CustomEndpointError::Validation(ProviderValidationError::InsecureRemoteEndpoint)
        ))
    ));

    let mut bad_hdr = local_spec("p4", "Bad Header", "http://127.0.0.1:11434");
    bad_hdr
        .extra_headers
        .insert("Authorization".into(), "Bearer leaked".into());
    assert!(matches!(
        mgr.upsert_profile(bad_hdr),
        Err(HarnessConnectionError::InvalidEndpoint(
            CustomEndpointError::ForbiddenHeader(_)
        ))
    ));
}

#[test]
fn persists_profiles_and_inherited_selections_across_restarts() {
    let dir = TempDir::new();
    let worker_scope = EffectiveScope::CrewWorker {
        project_id: "proj-a".into(),
        worker_preset: "reviewer".into(),
    };
    let proj_a = EffectiveScope::Project {
        project_id: "proj-a".into(),
    };
    {
        let mgr = open_mgr(&dir);
        for (id, name, port) in [
            ("global-prof", "Global Local", 11434),
            ("proj-prof", "Project Local", 11435),
            ("worker-prof", "Worker Local", 11436),
        ] {
            let url = format!("http://127.0.0.1:{port}");
            let mut spec = local_spec(id, name, &url);
            spec.allowed_models = Some(vec!["proj-m".into(), "work-m".into()]);
            mgr.upsert_profile(spec).expect("upsert");
        }
        mgr.set_scope_selection(EffectiveScope::Global, Some("global-prof".into()), None)
            .expect("g");
        mgr.set_scope_selection(
            proj_a.clone(),
            Some("proj-prof".into()),
            Some("proj-m".into()),
        )
        .expect("p");
        mgr.set_scope_selection(
            worker_scope.clone(),
            Some("worker-prof".into()),
            Some("work-m".into()),
        )
        .expect("w");
        assert!(matches!(
            mgr.set_scope_selection(
                worker_scope.clone(),
                Some("worker-prof".into()),
                Some("disabled".into())
            ),
            Err(HarnessConnectionError::InvalidModelId(_))
        ));
    }

    let restarted = open_mgr(&dir);
    assert_eq!(restarted.list_profiles().expect("list").len(), 3);

    let w = restarted
        .resolve_effective_selection(&worker_scope)
        .expect("ok")
        .expect("some");
    assert_eq!(
        (w.profile_id.as_str(), w.model_id.as_str()),
        ("worker-prof", "work-m")
    );
    assert_eq!(w.source_scope, worker_scope);

    let sched = EffectiveScope::ScheduledTask {
        project_id: "proj-a".into(),
        schedule_id: "nightly".into(),
    };
    let s = restarted
        .resolve_effective_selection(&sched)
        .expect("ok")
        .expect("some");
    assert_eq!(
        (s.profile_id.as_str(), s.model_id.as_str()),
        ("proj-prof", "proj-m")
    );
    assert_eq!(s.source_scope, proj_a);

    let proj_b = EffectiveScope::Project {
        project_id: "proj-b".into(),
    };
    let b = restarted
        .resolve_effective_selection(&proj_b)
        .expect("ok")
        .expect("some");
    assert_eq!(
        (b.profile_id.as_str(), b.source_scope),
        ("global-prof", EffectiveScope::Global)
    );

    let cleared = restarted
        .set_scope_selection(worker_scope, None, None)
        .expect("clear")
        .expect("fb");
    assert_eq!(cleared.profile_id, "proj-prof");

    restarted.delete_profile("proj-prof").expect("delete");
    let after = restarted
        .resolve_effective_selection(&proj_a)
        .expect("ok")
        .expect("global");
    assert_eq!(after.profile_id, "global-prof");
}

#[tokio::test]
async fn endpoint_edit_revocation_and_manual_model_fallback() {
    let server = MockProbeServer::start(|method, path| match (method, path) {
        ("GET", "/v1/models") => ("404 Not Found", "{}".into()),
        ("POST", "/v1/chat/completions") => (
            "200 OK",
            json!({ "id": "c1", "choices": [{ "message": { "role": "assistant", "content": "ok" } }] })
                .to_string(),
        ),
        _ => ("404 Not Found", "{}".into()),
    })
    .await;

    let dir = TempDir::new();
    let mgr = open_mgr(&dir);
    mgr.upsert_profile(local_spec("p1", "Manual Server", &server.base_url()))
        .expect("create");

    // Non-generating probe marks Reachable with manual model fallback when /models is 404.
    let ng = mgr
        .test_profile_connection("p1", false, CancellationToken::new())
        .await
        .expect("ng");
    assert_eq!(ng.status, "reachable");
    assert!(ng.manual_model_fallback && !ng.metered_tokens_sent);
    assert!(
        ng.profile
            .allowed_models
            .contains(&"local-manual-model".into())
    );

    // Metered probe reaches TextVerified.
    let tp = mgr
        .test_profile_connection("p1", true, CancellationToken::new())
        .await
        .expect("tp");
    assert_eq!(
        (tp.status.as_str(), tp.verification),
        ("text_verified", VerificationState::TextVerified)
    );
    mgr.validate_session_binding("p1", 1).expect("rev 1 valid");

    // Editing endpoint bumps revision, resets verification, and blocks stale session.
    let edited = mgr
        .upsert_profile(local_spec("p1", "Manual Server", "http://127.0.0.1:19999"))
        .expect("edit");
    assert_eq!(
        (edited.revision, edited.verification),
        (2, VerificationState::Configured)
    );
    assert_eq!(
        mgr.validate_session_binding("p1", 1),
        Err(HarnessConnectionError::EndpointChangedRebindRequired {
            profile_id: "p1".into(),
            session_revision: 1,
            current_revision: 2,
        })
    );
    mgr.validate_session_binding("p1", 2).expect("rev 2 valid");

    // Revoking marks Restricted and blocks subsequent bindings and probes.
    let rev = mgr.revoke_profile_credential("p1").expect("revoke");
    assert!(rev.credential_revoked && !rev.tools_permitted);
    assert_eq!(rev.verification, VerificationState::Restricted);
    assert_eq!(
        mgr.validate_session_binding("p1", 2),
        Err(HarnessConnectionError::CredentialRevoked {
            profile_id: "p1".into()
        })
    );
    let after = mgr
        .test_profile_connection("p1", false, CancellationToken::new())
        .await
        .expect("after");
    assert_eq!(
        (after.status.as_str(), after.verification),
        ("failed", VerificationState::Restricted)
    );

    // Cancelled probe fails cleanly without changing state.
    mgr.upsert_profile(local_spec("p-cancel", "Cancel", &server.base_url()))
        .expect("cancel");
    let tok = CancellationToken::new();
    tok.cancel();
    let cx = mgr
        .test_profile_connection("p-cancel", false, tok)
        .await
        .expect("cx");
    assert_eq!(
        (cx.status.as_str(), cx.error.as_deref()),
        ("failed", Some("probe cancelled"))
    );
}

#[tokio::test]
async fn keyed_profile_probe_revision_secret_isolation_revocation_and_reset() {
    const SECRET: &str = "sk-super-secret-value-4325";
    let server = MockProbeServer::start(|method, path| match (method, path) {
        ("GET", "/v1/models") => (
            "200 OK",
            json!({ "data": [{ "id": "m-keyed" }] }).to_string(),
        ),
        ("GET", "/v2/v1/models") => ("200 OK", json!({ "data": [{ "id": "m-v2" }] }).to_string()),
        _ => ("404 Not Found", "{}".into()),
    })
    .await;

    let dir = TempDir::new();
    let store =
        Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "test-epoch").expect("open store"));
    let resolver = Arc::new(MemoryHarnessCredentialResolver::new());
    let mgr = HarnessConnectionsManager::new(Arc::clone(&store), resolver.clone());

    let mut spec = local_spec("keyed-1", "Keyed Local", &server.base_url());
    spec.auth_mode = AuthMode::BearerKey;
    spec.credential_ref = Some("inst-1/API_KEY".into());
    let created = mgr.upsert_profile(spec.clone()).expect("create keyed");
    assert_eq!(created.revision, 1);
    resolver.put_bound("inst-1/API_KEY", &created.normalized_route, 1, SECRET);

    let probe1 = mgr
        .test_profile_connection("keyed-1", false, CancellationToken::new())
        .await
        .expect("probe rev 1");
    assert_eq!(probe1.status, "reachable");
    assert_eq!(probe1.verification, VerificationState::Reachable);

    // Changing model_id resets verification to Configured while keeping revision 1.
    let mut model_edit = spec.clone();
    model_edit.model_id = "other-model".into();
    let after_model = mgr.upsert_profile(model_edit).expect("edit model");
    assert_eq!(
        (
            after_model.revision,
            after_model.verification,
            after_model.tools_permitted
        ),
        (1, VerificationState::Configured, false)
    );

    // Changing extra_headers also resets verification to Configured.
    let _ = mgr
        .test_profile_connection("keyed-1", false, CancellationToken::new())
        .await
        .expect("re-probe");
    let mut hdr_edit = spec.clone();
    hdr_edit
        .extra_headers
        .insert("x-custom-tag".into(), "v1".into());
    let after_hdr = mgr.upsert_profile(hdr_edit).expect("edit headers");
    assert_eq!(after_hdr.verification, VerificationState::Configured);

    // Endpoint change bumps revision to 2; probe at revision 2 succeeds after rebind.
    let mut ep_edit = spec;
    ep_edit.endpoint_url = format!("{}/v2", server.base_url());
    let rev2 = mgr.upsert_profile(ep_edit).expect("edit endpoint");
    assert_eq!(rev2.revision, 2);
    assert!(resolver.rebind("inst-1/API_KEY", &rev2.normalized_route, 2));
    let probe2 = mgr
        .test_profile_connection("keyed-1", false, CancellationToken::new())
        .await
        .expect("probe rev 2");
    assert_eq!(probe2.status, "reachable");
    assert_eq!(probe2.verification, VerificationState::Reachable);

    // Raw secret must NEVER appear in SQLite settings JSON or probe result JSON.
    let persisted_raw = store
        .setting(STORAGE_KEY)
        .expect("read setting")
        .expect("present");
    assert!(!persisted_raw.contains(SECRET), "secret leaked to SQLite");
    let probe_json = serde_json::to_string(&probe2).expect("serialize probe");
    assert!(
        !probe_json.contains(SECRET),
        "secret leaked to probe output"
    );

    // Revoking propagates to the credential resolver so resolve() returns Revoked.
    mgr.revoke_profile_credential("keyed-1").expect("revoke");
    let plan = super::secret_tests::plan_for(&rev2);
    assert_eq!(
        resolver.resolve(&plan).unwrap_err(),
        CredentialError::Revoked
    );

    // model_override without profile_id is rejected.
    assert!(matches!(
        mgr.set_scope_selection(EffectiveScope::Global, None, Some("orphan-model".into())),
        Err(HarnessConnectionError::InvalidModelId(_))
    ));
}

#[test]
fn model_settings_survive_legacy_updates_and_expire_with_membership_and_route() {
    let dir = TempDir::new();
    let mgr = open_mgr(&dir);
    let mut spec = local_spec("profile", "Profile", "http://127.0.0.1:8090/v1");
    let id = "vendor/B:2".to_owned();
    spec.allowed_models = Some(vec![id.clone()]);
    let entry = HarnessModelSettings {
        detected: Some(orbyn_harness::HarnessModelDetails {
            id: id.clone(),
            context_window: Some(8192),
            supports_tools: Some(true),
            ..Default::default()
        }),
        ..Default::default()
    };
    spec.model_settings = Some(BTreeMap::from([(id.clone(), entry.clone())]));
    let first = mgr.upsert_profile(spec.clone()).unwrap();
    assert!(!first.tools_permitted);
    assert_eq!(
        mgr.get_profile("profile").unwrap().model_settings[&id],
        entry
    );
    let mut legacy = spec.clone();
    legacy.allowed_models = None;
    legacy.model_settings = None;
    legacy.max_context_tokens = None;
    let saved = mgr.upsert_profile(legacy.clone()).unwrap();
    assert_eq!(saved.model_settings, first.model_settings);
    assert_eq!(saved.capabilities.max_context_tokens, Some(32768));
    legacy.clear_context_limit = true;
    legacy.allowed_models = Some(vec![]);
    let cleared = mgr.upsert_profile(legacy.clone()).unwrap();
    assert_eq!(cleared.capabilities.max_context_tokens, None);
    assert!(cleared.model_settings.is_empty());
    assert!(cleared.capabilities.version > first.capabilities.version);
    mgr.upsert_profile(spec).unwrap();
    legacy.endpoint_url = "http://127.0.0.1:8091/v1".into();
    legacy.allowed_models = Some(vec![id]);
    assert!(
        mgr.upsert_profile(legacy)
            .unwrap()
            .model_settings
            .is_empty()
    );
}

#[test]
fn model_settings_reject_mismatched_or_inflated_declarations_before_save() {
    let dir = TempDir::new();
    let mgr = open_mgr(&dir);
    let mut spec = local_spec("profile", "Profile", "http://127.0.0.1:8090/v1");
    let id = spec.model_id.clone();
    let details = orbyn_harness::HarnessModelDetails {
        id: id.clone(),
        supports_tools: Some(false),
        ..Default::default()
    };
    for changed in [
        orbyn_harness::HarnessModelDetails {
            id: "unrelated".into(),
            ..details.clone()
        },
        orbyn_harness::HarnessModelDetails {
            supports_tools: Some(true),
            ..details.clone()
        },
        orbyn_harness::HarnessModelDetails {
            context_window: Some(0),
            ..details.clone()
        },
    ] {
        spec.model_settings = Some(BTreeMap::from([(
            id.clone(),
            HarnessModelSettings {
                detected: Some(details.clone()),
                overrides: Some(changed),
                preferred_effort: None,
            },
        )]));
        assert!(mgr.upsert_profile(spec.clone()).is_err());
        assert!(mgr.get_profile("profile").is_err());
    }
}

#[tokio::test]
async fn secondary_tool_probe_never_upgrades_primary_or_survives_removal() {
    let server=MockProbeServer::start(|method,_|match method {
        "GET"=>("200 OK",json!({"data":[{"id":"B"}]}).to_string()),
        "POST"=>("200 OK",json!({"choices":[{"message":{"role":"assistant","tool_calls":[{"id":"1","type":"function","function":{"name":"ping","arguments":"{}"}}]}}]}).to_string()),
        _=>("404 Not Found","{}".into()),
    }).await;
    let dir = TempDir::new();
    let mgr = open_mgr(&dir);
    let mut spec = local_spec("team", "Team", &server.base_url());
    spec.allowed_models = Some(vec!["B".into()]);
    mgr.upsert_profile(spec.clone()).unwrap();
    let probe = |id| {
        mgr.test_model_connection(
            "team",
            Some(id),
            ProbePolicy::metered_tools(),
            CancellationToken::new(),
        )
    };
    assert!(probe("b").await.is_err());
    let result = probe("B").await.unwrap();
    assert_eq!(result.model_id, "B");
    assert!(result.capabilities.tools_verified(result.verification));
    assert!(!result.profile.tools_permitted);
    assert_eq!(result.profile.verification, VerificationState::Configured);
    let persisted = mgr.get_profile("team").unwrap();
    assert!(persisted.model_evidence["B"].tested_at_ms > 0);
    let (state, caps) = persisted.model_proof("B");
    assert!(caps.tools_verified(state));
    mgr.set_scope_selection(
        EffectiveScope::Global,
        Some("team".into()),
        Some("B".into()),
    )
    .unwrap();
    assert!(
        mgr.resolve_effective_selection(&EffectiveScope::Global)
            .unwrap()
            .unwrap()
            .tools_permitted
    );
    let free = ProbePolicy::default();
    let cancel = CancellationToken::new();
    let down = mgr
        .test_model_connection("team", Some("B"), free, cancel)
        .await
        .unwrap();
    assert!(!down.capabilities.tools_verified(down.verification));
    let again = probe("B").await.unwrap();
    assert_eq!(again.capabilities.observed_tools, Some(true));
    spec.allowed_models = Some(vec![]);
    let removed = mgr.upsert_profile(spec).unwrap();
    assert!(removed.model_evidence.is_empty());
    let (state, caps) = removed.model_proof("B");
    assert!(!caps.tools_verified(state));
}
