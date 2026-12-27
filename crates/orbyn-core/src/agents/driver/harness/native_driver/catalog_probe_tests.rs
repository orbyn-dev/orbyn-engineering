use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use orbyn_contracts::{AuthState, ReadinessStageStatus, ReadinessStep};
use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, EndpointUrlMode, ModelTransport,
    ProviderProfile, ProviderProtocol, TurnInput, TurnLimits, VerificationState,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::catalog::catalog_from_connections;
use super::routing::{RoutedTransport, resolve_admitted_route};
use super::{ORBYN_HARNESS_ENGINE_ID, OrbynHarnessDriver};
use crate::agents::driver::harness::connections::{
    EffectiveScope, HarnessConnectionsManager, UpsertProfileSpec,
};
use crate::agents::driver::harness::credentials::{
    InstanceSecretHarnessResolver, MemoryHarnessCredentialResolver,
};
use crate::agents::driver::{EngineDriver, RunKind, RunSpec};
use crate::agents::providers::readiness::provider_readiness_with;
use crate::credentials::{INSTANCE_ENV_DEV_SERVICE, InstanceSecrets, MemoryBackend};
use crate::store::Store;
use crate::testing::TempDir;

fn run_spec(model: Option<&str>, effort: Option<&str>) -> RunSpec {
    RunSpec {
        run_id: "r1".into(),
        thread_id: "t-missing".into(),
        cwd: PathBuf::from("/tmp"),
        checkout: PathBuf::from("/tmp"),
        library: PathBuf::from("/tmp"),
        local_skills: None,
        prompt: "hi".into(),
        user_prompt: "hi".into(),
        context: String::new(),
        kind: RunKind::Turn,
        mode: orbyn_contracts::PermissionMode::Supervised,
        model: model.map(str::to_owned),
        effort: effort.map(str::to_owned),
        options: BTreeMap::new(),
        resume: None,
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

fn upsert_spec(
    id: &str,
    name: &str,
    url: &str,
    auth: AuthMode,
    api_key: Option<&str>,
    model_id: &str,
    allowed: Option<Vec<String>>,
) -> UpsertProfileSpec {
    UpsertProfileSpec {
        profile_id: id.into(),
        name: name.into(),
        protocol: ProviderProtocol::OpenAiChatCompletions,
        url_mode: EndpointUrlMode::BaseUrl,
        endpoint_url: url.into(),
        auth_mode: auth,
        credential_ref: None,
        api_key: api_key.map(crate::agents::driver::harness::credentials::RedactedSecret::new),
        model_id: model_id.into(),
        model_settings: None,
        clear_context_limit: false,
        allowed_models: allowed,
        explicit_local_trust: true,
        extra_headers: BTreeMap::new(),
        max_context_tokens: Some(64_000),
    }
}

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

#[test]
fn multi_model_catalog_emits_all_allowed_models_respects_default_and_routes_non_primary() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "epoch").unwrap());
    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    let mgr = Arc::new(HarnessConnectionsManager::new(
        Arc::clone(&store),
        creds.clone(),
    ));

    mgr.upsert_profile(upsert_spec(
        "ollama",
        "Ollama Local",
        "http://127.0.0.1:11434/v1",
        AuthMode::NoneLocalTrusted,
        None,
        "qwen2.5-coder:7b",
        Some(vec!["qwen2.5-coder:7b".into(), "deepseek-r1:14b".into()]),
    ))
    .unwrap();
    mgr.upsert_profile(upsert_spec(
        "revoked-one",
        "Revoked Profile",
        "http://127.0.0.1:11435/v1",
        AuthMode::NoneLocalTrusted,
        None,
        "hidden-model",
        None,
    ))
    .unwrap();
    mgr.revoke_profile_credential("revoked-one").unwrap();

    mgr.upsert_profile(upsert_spec(
        "unconfigured-keyed",
        "OpenAI Missing Key",
        "https://api.openai.com/v1",
        AuthMode::BearerKey,
        None,
        "gpt-5-hidden",
        None,
    ))
    .unwrap();

    // Without effective global selection, first model is default; revoked and keyless profiles are hidden.
    let cat1 = catalog_from_connections(Some(&mgr), None);
    assert_eq!(cat1.models.len(), 2);
    assert_eq!(cat1.models[0].id, "ollama:qwen2.5-coder:7b");
    assert_eq!(cat1.models[0].label, "Ollama Local · qwen2.5-coder:7b");
    assert_eq!(cat1.models[0].description.as_deref(), Some("Ollama Local"));
    assert!(cat1.models[0].is_default);
    assert_eq!(cat1.models[1].id, "ollama:deepseek-r1:14b");
    assert!(!cat1.models[1].is_default);
    assert_eq!(cat1.models[1].options[0].values[1].id, "medium");

    // Once a key is saved on the keyed profile, it becomes usable and appears in the catalog.
    mgr.save_profile_secret(
        "unconfigured-keyed",
        crate::agents::driver::harness::credentials::RedactedSecret::new("sk-now-usable-123"),
    )
    .unwrap();
    let cat_with_key = catalog_from_connections(Some(&mgr), None);
    assert!(
        cat_with_key
            .models
            .iter()
            .any(|m| m.id == "unconfigured-keyed:gpt-5-hidden")
    );
    mgr.delete_profile("unconfigured-keyed").unwrap();

    // Setting global effective selection to the second allowed model flips is_default cleanly.
    mgr.set_scope_selection(
        EffectiveScope::Global,
        Some("ollama".into()),
        Some("deepseek-r1:14b".into()),
    )
    .unwrap();
    let cat2 = catalog_from_connections(Some(&mgr), None);
    assert!(!cat2.models[0].is_default);
    assert!(cat2.models[1].is_default);

    // Routing accepts "{profile_id}:{allowed_model}" even when model_id itself contains ':'.
    let policy = super::coding::CodingModePolicy::evaluate(
        false,
        &run_spec(Some("ollama:deepseek-r1:14b"), None),
        &[],
        crate::agents::driver::harness::verify_cmd::HostConfinementCapability::Unsupported {
            reason: "test".into(),
        },
    );
    let admitted = resolve_admitted_route(
        &run_spec(Some("ollama:deepseek-r1:14b"), Some("high")),
        &store,
        Some(&mgr),
        creds,
        None,
        &policy,
        &[],
        false,
    )
    .expect("routes non-primary allowed model");
    assert_eq!(admitted.plan.profile_id, "ollama");
    assert_eq!(admitted.plan.requested_model, "deepseek-r1:14b");
}

#[tokio::test]
async fn extra_headers_and_reasoning_effort_reach_all_three_transports() {
    #[derive(Clone)]
    struct Seen {
        headers: BTreeMap<String, String>,
        body: Value,
    }
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_srv = Arc::clone(&seen);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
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
            let seen_c = Arc::clone(&seen_srv);
            tokio::spawn(async move {
                let (mut buf, mut tmp) = (Vec::new(), [0u8; 4096]);
                let head_end = loop {
                    let n = s.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break p + 4;
                    }
                };
                let head = String::from_utf8_lossy(&buf[..head_end]);
                let mut lines = head.lines();
                let path = lines
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_owned();
                let (mut headers, mut cl) = (BTreeMap::new(), 0usize);
                for (k, v) in lines.filter_map(|l| l.split_once(':')) {
                    let (kl, vt) = (k.trim().to_ascii_lowercase(), v.trim().to_owned());
                    if kl == "content-length" {
                        cl = vt.parse().unwrap_or(0);
                    }
                    headers.insert(kl, vt);
                }
                let mut body = buf[head_end..].to_vec();
                while body.len() < cl {
                    let n = s.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&tmp[..n]);
                }
                let json_body: Value =
                    serde_json::from_slice(&body[..cl.min(body.len())]).unwrap_or(Value::Null);
                seen_c.lock().unwrap().push(Seen {
                    headers,
                    body: json_body,
                });
                let sse = if path.ends_with("/responses") {
                    "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"ok\"}\n\nevent: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n"
                } else if path.ends_with("/messages") {
                    "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}}\n\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":1}}\n\ndata: {\"type\":\"message_stop\"}\n\n"
                } else {
                    "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{sse}"
                );
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });

    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    let extra = BTreeMap::from([
        ("HTTP-Referer".into(), "https://orbyn.dev".into()),
        ("X-Title".into(), "Orbyn".into()),
        ("Authorization".into(), "Bearer smuggled-must-drop".into()),
    ]);
    let cases = [
        (
            ProviderProtocol::OpenAiChatCompletions,
            format!("http://127.0.0.1:{port}/v1/chat/completions"),
            AuthMode::BearerKey,
            "oai-chat",
            Some("high"),
        ),
        (
            ProviderProtocol::OpenAiResponses,
            format!("http://127.0.0.1:{port}/v1/responses"),
            AuthMode::BearerKey,
            "oai-resp",
            Some("medium"),
        ),
        (
            ProviderProtocol::AnthropicMessages,
            format!("http://127.0.0.1:{port}/v1/messages"),
            AuthMode::AnthropicApiKey,
            "anth-msg",
            Some("low"),
        ),
        (
            ProviderProtocol::OpenAiChatCompletions,
            format!("http://127.0.0.1:{port}/chat/completions"),
            AuthMode::BearerKey,
            "ds-chat",
            None,
        ),
        (
            ProviderProtocol::AnthropicMessages,
            format!("http://127.0.0.1:{port}/anthropic/v1/messages"),
            AuthMode::AnthropicApiKey,
            "ds-msg",
            None,
        ),
    ];

    for (protocol, route, auth_mode, id, effort) in cases {
        let cred_ref = format!("harness:{id}/API_KEY");
        creds.put_bound(&cred_ref, &route, 1, "sk-real-token");
        let model = if id.starts_with("ds-") {
            "deepseek-flash"
        } else {
            "test-model"
        };
        let profile = ProviderProfile {
            profile_id: id.into(),
            revision: 1,
            name: id.into(),
            protocol,
            base_url: route.clone(),
            normalized_route: route.clone(),
            auth_mode,
            credential_ref: Some(cred_ref),
            model_id: model.into(),
            capabilities: CapabilitySnapshot::default(),
            verification: VerificationState::TextVerified,
            explicit_local_trust: true,
            extra_headers: extra.clone(),
        };
        let mut plan = AdmittedProviderPlan::from_profile(&profile, model, 0).unwrap();
        // Also defensively test smuggling a forbidden header directly onto the plan.
        plan.extra_headers
            .insert("authorization".into(), "Bearer smuggled".into());
        let options = if id.starts_with("ds-") {
            for invalid in ["medium", "xhigh", "bad value"] {
                assert!(
                    RoutedTransport::from_plan_for_route(
                        &plan,
                        creds.clone(),
                        Vec::new(),
                        &route,
                        Some(invalid),
                        true
                    )
                    .is_err()
                );
            }
            vec![
                None,
                Some("off"),
                Some("on"),
                Some("low"),
                Some("high"),
                Some("max"),
            ]
        } else {
            vec![effort]
        };
        for effort in options {
            let transport = RoutedTransport::from_plan_for_route(
                &plan,
                creds.clone(),
                Vec::new(),
                &route,
                effort,
                id.starts_with("ds-"),
            )
            .unwrap();
            let (tx, mut rx) = mpsc::channel(16);
            let input = TurnInput {
                images: Vec::new(),
                run_id: format!("run-{id}"),
                thread_id: "t1".into(),
                user_prompt: "hi".into(),
                context: String::new(),
                model: Some(model.into()),
                limits: TurnLimits::default(),
                tool_results: Vec::new(),
            };
            transport
                .stream_turn(&input, tx, CancellationToken::new())
                .await
                .expect("stream ok");
            while rx.recv().await.is_some() {}
        }
    }

    let captured = seen.lock().unwrap().clone();
    assert_eq!(captured.len(), 15);
    for req in &captured {
        assert_eq!(
            req.headers.get("http-referer").map(String::as_str),
            Some("https://orbyn.dev")
        );
        assert_eq!(
            req.headers.get("x-title").map(String::as_str),
            Some("Orbyn")
        );
    }
    assert_eq!(
        captured[0].headers.get("authorization").map(String::as_str),
        Some("Bearer sk-real-token")
    );
    assert_eq!(
        captured[1].headers.get("authorization").map(String::as_str),
        Some("Bearer sk-real-token")
    );
    assert_eq!(
        captured[2].headers.get("x-api-key").map(String::as_str),
        Some("sk-real-token")
    );
    assert!(!captured[2].headers.contains_key("authorization"));

    assert_eq!(captured[0].body["reasoning_effort"], "high");
    assert_eq!(captured[1].body["reasoning"], json!({ "effort": "medium" }));
    assert_eq!(
        captured[2].body["thinking"],
        json!({ "type": "enabled", "budget_tokens": 1024 })
    );
    assert_eq!(captured[2].body["max_tokens"], 5120);

    for (rows, is_chat) in [(&captured[3..9], true), (&captured[9..], false)] {
        assert!(rows[0].body.get("thinking").is_none());
        assert_eq!(rows[1].body["thinking"], json!({"type":"disabled"}));
        for row in &rows[..3] {
            assert!(row.body.get("reasoning_effort").is_none());
            assert!(row.body.get("output_config").is_none());
        }
        for row in &rows[2..] {
            assert_eq!(row.body["thinking"], json!({"type":"enabled"}));
        }
        for (row, level) in rows[3..].iter().zip(["low", "high", "max"]) {
            if is_chat {
                assert_eq!(row.body["reasoning_effort"], level);
                assert!(row.body.get("output_config").is_none());
            } else {
                assert_eq!(row.body["output_config"], json!({"effort":level}));
                assert!(row.body.get("reasoning_effort").is_none());
            }
        }
    }
    stop.cancel();
    task.abort();
}

#[test]
fn direct_deepseek_catalog_defaults_to_provider_on_both_routes() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "epoch").unwrap());
    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    let mgr = HarnessConnectionsManager::new(store, creds);
    for (id, protocol, url) in [
        (
            "chat",
            ProviderProtocol::OpenAiChatCompletions,
            "https://api.deepseek.com",
        ),
        (
            "messages",
            ProviderProtocol::AnthropicMessages,
            "https://api.deepseek.com/anthropic",
        ),
    ] {
        let mut spec = upsert_spec(
            id,
            id,
            url,
            AuthMode::BearerKey,
            Some("sk-fixture-deepseek"),
            "deepseek-flash",
            None,
        );
        spec.protocol = protocol;
        mgr.upsert_profile(spec).unwrap();
    }
    let catalog = catalog_from_connections(Some(&mgr), None);
    assert_eq!(catalog.models.len(), 2);
    for model in catalog.models {
        let levels = &model.options[0].values;
        assert_eq!(
            levels.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
            ["default", "off", "on", "low", "high", "max"]
        );
        assert!(levels[0].default);
        assert!(levels.iter().skip(1).all(|v| !v.default));
    }
}
