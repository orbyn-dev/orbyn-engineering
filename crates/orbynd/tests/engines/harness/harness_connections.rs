//! Real-service HTTP integration tests for persistent harness provider profiles,
//! explicit connection probes, revocation, effective inherited model resolution,
//! restart persistence, and `Person` vs `Local` route access control.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use reqwest::Method;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::support::{Options, Service, TempDir};

struct LoopbackModelServer {
    addr: std::net::SocketAddr,
    hits: Arc<AtomicUsize>,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl LoopbackModelServer {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_c = Arc::clone(&hits);
        let stop = CancellationToken::new();
        let stop_c = stop.clone();
        let task = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    biased;
                    _ = stop_c.cancelled() => break,
                    res = listener.accept() => res,
                };
                let Ok((mut stream, _)) = accepted else { break };
                let hits = Arc::clone(&hits_c);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let mut parts = req.lines().next().unwrap_or("").split_whitespace();
                    let (m, p) = (parts.next().unwrap_or("GET"), parts.next().unwrap_or("/"));
                    hits.fetch_add(1, Ordering::SeqCst);
                    let (st, body) = match (m, p) {
                        ("GET", "/v1/models") => (
                            "200 OK",
                            json!({ "data": [{ "id": "local-discovered-a" }] }).to_string(),
                        ),
                        ("POST", "/v1/chat/completions") => (
                            "200 OK",
                            json!({
                                "id": "c1",
                                "choices": [{ "message": { "role": "assistant", "content": "ok" } }]
                            })
                            .to_string(),
                        ),
                        _ => ("404 Not Found", "{}".into()),
                    };
                    let resp = format!(
                        "HTTP/1.1 {st}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        Self {
            addr,
            hits,
            stop,
            task,
        }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }
}

impl Drop for LoopbackModelServer {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

fn local_payload(id: &str, name: &str, url: &str) -> Value {
    json!({
        "profile_id": id, "name": name, "protocol": "open_ai_chat_completions",
        "url_mode": "base_url", "endpoint_url": url, "auth_mode": "none_local_trusted",
        "model_id": "local-default-model", "explicit_local_trust": true
    })
}

async fn call(
    svc: &Service,
    m: Method,
    path: &str,
    body: Option<Value>,
    key: Option<&str>,
) -> (u16, Value) {
    let mut req = svc
        .client
        .request(m, format!("{}{}", svc.url, path))
        .bearer_auth(&svc.token);
    if let Some(k) = key {
        req = req.header("x-orbyn-person", k);
    }
    if let Some(b) = body {
        req = req.json(&b);
    }
    let resp = req.send().await.expect("http request");
    let st = resp.status().as_u16();
    let text = resp.text().await.expect("body text");
    let val = if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    };
    (st, val)
}

async fn post_profile(svc: &Service, payload: Value, key: Option<&str>) -> (u16, Value) {
    call(
        svc,
        Method::POST,
        "/api/harness/profiles",
        Some(payload),
        key,
    )
    .await
}

async fn test_probe(svc: &Service, id: &str, body: Value, key: Option<&str>) -> (u16, Value) {
    let path = format!("/api/harness/profiles/{id}/test");
    call(svc, Method::POST, &path, Some(body), key).await
}

async fn put_eff(svc: &Service, body: Value, key: Option<&str>) -> (u16, Value) {
    call(
        svc,
        Method::PUT,
        "/api/harness/effective-model",
        Some(body),
        key,
    )
    .await
}

async fn get_eff(svc: &Service, query: &str) -> (u16, Value) {
    let path = format!("/api/harness/effective-model{query}");
    call(svc, Method::GET, &path, None, None).await
}

#[tokio::test]
async fn crud_probe_inheritance_and_restart_persistence() {
    let server = LoopbackModelServer::start().await;
    let dir = TempDir::new();
    let svc = Service::start(&dir.path().join("data"), Options::default());
    let url = server.base_url();

    let (st, list) = call(&svc, Method::GET, "/api/harness/profiles", None, None).await;
    assert_eq!((st, list["profiles"].clone()), (200, json!([])));

    let p_glob = local_payload("global-local", "Global Local", &url);
    let (st, c) = post_profile(&svc, p_glob, None).await;
    assert_eq!(st, 200);
    assert_eq!(c["revision"], 1);
    assert_eq!(c["verification"], "configured");
    assert_eq!(c["is_local_loopback"], true);
    let p_proj = local_payload("project-local", "Project Local", &url);
    assert_eq!(post_profile(&svc, p_proj, None).await.0, 200);
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);

    let body = json!({ "allow_metered_text_probe": false });
    let (st, p) = test_probe(&svc, "global-local", body, None).await;
    assert_eq!(st, 200);
    assert_eq!(p["status"], "reachable");
    assert_eq!(p["verification"], "reachable");
    assert_eq!(p["metered_tokens_sent"], false);
    assert_eq!(p["discovered_models"], json!(["local-discovered-a"]));

    let body = json!({ "allow_metered_text_probe": true });
    let (st, tp) = test_probe(&svc, "global-local", body, None).await;
    assert_eq!((st, tp["status"].as_str()), (200, Some("text_verified")));
    assert_eq!(tp["verification"], "text_verified");

    let (st, cx) = test_probe(&svc, "project-local", json!({ "cancel": true }), None).await;
    assert_eq!((st, cx["status"].as_str()), (200, Some("failed")));
    assert_eq!(cx["error"], "probe cancelled");

    assert_eq!(
        put_eff(&svc, json!({ "profile_id": "global-local" }), None)
            .await
            .0,
        200
    );
    let proj_sel = json!({
        "project_id": "proj-1",
        "profile_id": "project-local",
        "model_override": "custom-proj-model"
    });
    assert_eq!(put_eff(&svc, proj_sel, None).await.0, 200);

    let rev_path = "/api/harness/profiles/project-local/revoke";
    let (st, rev) = call(&svc, Method::POST, rev_path, Some(json!({})), None).await;
    assert_eq!(
        (st, rev["verification"].as_str()),
        (200, Some("restricted"))
    );
    assert_eq!(rev["credential_revoked"], true);

    // Restart service on same data_dir and confirm full persistence.
    let svc = svc.restart();
    let (st, after) = call(&svc, Method::GET, "/api/harness/profiles", None, None).await;
    assert_eq!(
        (st, after["profiles"].as_array().expect("arr").len()),
        (200, 2)
    );

    let (st, s) = get_eff(&svc, "?project_id=proj-1&schedule_id=nightly").await;
    assert_eq!(st, 200);
    assert_eq!(s["effective"]["profile_id"], "project-local");
    assert_eq!(s["effective"]["model_id"], "custom-proj-model");
    assert_eq!(s["effective"]["verification"], "restricted");
    assert_eq!(s["effective"]["source_scope"]["kind"], "project");

    let (st, w) = get_eff(&svc, "?project_id=proj-2&worker_preset=reviewer").await;
    assert_eq!(st, 200);
    assert_eq!(w["effective"]["profile_id"], "global-local");
    assert_eq!(w["effective"]["verification"], "text_verified");
    assert_eq!(w["effective"]["source_scope"]["kind"], "global");

    let del_path = "/api/harness/profiles/project-local";
    assert_eq!(
        call(&svc, Method::DELETE, del_path, None, None).await.0,
        204
    );
    assert_eq!(
        call(&svc, Method::DELETE, del_path, None, None).await.0,
        404
    );
}

#[tokio::test]
async fn validation_duplicate_name_missing_key_and_person_route_access_control() {
    let dir = TempDir::new();
    let svc = Service::start(
        &dir.path().join("data"),
        Options {
            args: vec!["--parent-stdin".into()],
            env: vec![("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into())],
        },
    );
    let key = svc.person_key.clone().expect("person key");

    for path in ["/api/harness/profiles", "/api/harness/effective-model"] {
        assert_eq!(call(&svc, Method::GET, path, None, None).await.0, 200);
    }

    let p1 = local_payload("p1", "Primary Local", "http://127.0.0.1:11434");
    for (m, path, body) in [
        (Method::POST, "/api/harness/profiles", Some(p1.clone())),
        (Method::DELETE, "/api/harness/profiles/p1", None),
        (
            Method::POST,
            "/api/harness/profiles/p1/revoke",
            Some(json!({})),
        ),
        (
            Method::POST,
            "/api/harness/profiles/p1/test",
            Some(json!({})),
        ),
        (
            Method::PUT,
            "/api/harness/profiles/p1/secret",
            Some(json!({ "api_key": "sk-test-secret" })),
        ),
        (
            Method::POST,
            "/api/harness/discover-models",
            Some(json!({
                "protocol": "open_ai_chat_completions",
                "endpoint_url": "http://127.0.0.1:11434/v1",
                "auth_mode": "none_local_trusted",
                "explicit_local_trust": true
            })),
        ),
        (
            Method::PUT,
            "/api/harness/effective-model",
            Some(json!({ "profile_id": "p1" })),
        ),
    ] {
        let (st, err) = call(&svc, m, path, body, None).await;
        assert_eq!((st, err["code"].as_str()), (403, Some("person_required")));
    }

    assert_eq!(post_profile(&svc, p1, Some(&key)).await.0, 200);
    let p2 = local_payload("p2", "primary local", "http://127.0.0.1:11435");
    let (st, dup) = post_profile(&svc, p2, Some(&key)).await;
    assert_eq!((st, dup["code"].as_str()), (409, Some("duplicate_name")));

    let bad_http = json!({
        "profile_id": "bad-http", "name": "Insecure Remote",
        "protocol": "open_ai_chat_completions", "endpoint_url": "http://api.example.com/v1",
        "auth_mode": "bearer_key", "credential_ref": "inst/OPENAI_API_KEY",
        "model_id": "gpt-4o", "explicit_local_trust": false
    });
    let bad_hdr = json!({
        "profile_id": "bad-hdr", "name": "Forbidden Header",
        "protocol": "open_ai_chat_completions", "endpoint_url": "http://127.0.0.1:11434",
        "auth_mode": "none_local_trusted", "model_id": "local-model",
        "explicit_local_trust": true, "extra_headers": { "Authorization": "Bearer secret" }
    });
    for bad in [bad_http, bad_hdr] {
        let (st, err) = post_profile(&svc, bad, Some(&key)).await;
        assert_eq!((st, err["code"].as_str()), (400, Some("invalid_endpoint")));
    }

    let keyed = json!({
        "profile_id": "keyed-missing", "name": "Keyed Missing",
        "protocol": "open_ai_chat_completions", "endpoint_url": "https://api.openai.com/v1",
        "auth_mode": "bearer_key", "credential_ref": "nonexistent-instance/OPENAI_API_KEY",
        "model_id": "gpt-4o", "explicit_local_trust": false
    });
    assert_eq!(post_profile(&svc, keyed, Some(&key)).await.0, 200);
    let body = json!({ "allow_metered_text_probe": false });
    let (st, miss) = test_probe(&svc, "keyed-missing", body, Some(&key)).await;
    assert_eq!((st, miss["status"].as_str()), (200, Some("failed")));
    assert_eq!(miss["verification"], "configured");
    assert!(miss["error"].as_str().is_some_and(|e| !e.is_empty()));
}

#[tokio::test]
async fn secret_save_discover_models_multi_model_catalog_and_engine_invalidation() {
    const KEY_1: &str = "sk-e2e-harness-key-primary-9001";
    const KEY_2: &str = "sk-e2e-harness-key-rotated-9002";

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
                let mut parts = head.lines().next().unwrap_or("").split_whitespace();
                let (m, p) = (parts.next().unwrap_or("GET"), parts.next().unwrap_or("/"));
                let auth_ok = head.lines().any(|l| {
                    l.eq_ignore_ascii_case(&format!("authorization: Bearer {KEY_1}"))
                        || l.eq_ignore_ascii_case(&format!("authorization: Bearer {KEY_2}"))
                });
                let (st, body) = if !auth_ok {
                    (
                        "401 Unauthorized",
                        json!({ "error": { "message": format!("rejected {KEY_1}") } }).to_string(),
                    )
                } else if (m, p) == ("GET", "/v1beta/openai/models") {
                    (
                        "200 OK",
                        json!({ "data": [{ "id": "gemini-2.5-pro" }, { "id": "gemini-2.5-flash" }] })
                            .to_string(),
                    )
                } else if (m, p) == ("POST", "/v1beta/openai/chat/completions") {
                    (
                        "200 OK",
                        json!({
                            "id": "c1",
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": null,
                                    "tool_calls": [{
                                        "id": "call_ping",
                                        "type": "function",
                                        "function": { "name": "ping", "arguments": "{}" }
                                    }]
                                }
                            }]
                        })
                        .to_string(),
                    )
                } else {
                    ("404 Not Found", "{}".into())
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
    let svc = Service::start(
        &dir.path().join("data"),
        Options {
            args: Vec::new(),
            env: vec![("ORBYN_E2E_MEMORY_CREDENTIALS".into(), "1".into())],
        },
    );
    let url = format!("http://127.0.0.1:{port}/v1beta/openai");

    // 1. Before any profile exists, orbyn-harness honestly reports logged_out & empty models.
    let engines_0 = svc.json("/api/engines").await;
    let h0 = engines_0
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == "orbyn-harness")
        .expect("harness listed");
    assert_eq!(h0["auth"], "logged_out");
    let models_0 = svc.json("/api/engines/orbyn-harness/models").await;
    assert_eq!(models_0["models"], json!([]));

    // 2. Pre-save free model discovery over Gemini-style /v1beta/openai prefix (0 persistence!).
    let (st, disc) = call(
        &svc,
        Method::POST,
        "/api/harness/discover-models",
        Some(json!({
            "protocol": "open_ai_chat_completions",
            "url_mode": "base_url",
            "endpoint_url": url,
            "auth_mode": "bearer_key",
            "api_key": KEY_1,
            "explicit_local_trust": true
        })),
        None,
    )
    .await;
    assert_eq!(st, 200, "{disc}");
    assert_eq!(disc["error"], Value::Null);
    assert_eq!(
        disc["discovered_models"],
        json!(["gemini-2.5-pro", "gemini-2.5-flash"])
    );
    assert!(!disc.to_string().contains(KEY_1));
    assert_eq!(
        call(&svc, Method::GET, "/api/harness/profiles", None, None)
            .await
            .1["profiles"],
        json!([])
    );

    // 3. Atomic create + inline api_key + curated allowed_models invalidates engine cache!
    let (st, created) = post_profile(
        &svc,
        json!({
            "profile_id": "gemini-gw",
            "name": "Gemini Gateway",
            "protocol": "open_ai_chat_completions",
            "url_mode": "base_url",
            "endpoint_url": url,
            "auth_mode": "bearer_key",
            "api_key": KEY_1,
            "model_id": "gemini-2.5-pro",
            "allowed_models": ["gemini-2.5-pro", "gemini-2.5-flash"],
            "explicit_local_trust": true
        }),
        None,
    )
    .await;
    assert_eq!(st, 200, "{created}");
    assert_eq!(created["has_credential"], true);
    assert_eq!(created["credential_ref"], "harness:gemini-gw/API_KEY");
    assert!(!created.to_string().contains(KEY_1));

    // Immediately visible in /api/engines (logged_in) AND /api/engines/orbyn-harness/models!
    let engines_1 = svc.json("/api/engines").await;
    let h1 = engines_1
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == "orbyn-harness")
        .unwrap();
    assert_eq!(h1["auth"], "logged_in");
    let models_1 = svc.json("/api/engines/orbyn-harness/models").await;
    let ids: Vec<&str> = models_1["models"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert_eq!(
        ids,
        vec!["gemini-gw:gemini-2.5-pro", "gemini-gw:gemini-2.5-flash"]
    );

    // 4. Real tool-call verification probe succeeds with stored keychain secret!
    let (st, probe) = test_probe(
        &svc,
        "gemini-gw",
        json!({ "allow_metered_tool_probe": true }),
        None,
    )
    .await;
    assert_eq!(st, 200, "{probe}");
    assert_eq!(probe["status"], "tools_verified");
    assert_eq!(probe["profile"]["tools_permitted"], true);
    assert_eq!(probe["profile"]["has_credential"], true);

    // 5. Rotate key via PUT /api/harness/profiles/{id}/secret; invalid empty key returns 400 with zero echo.
    let (st, bad) = call(
        &svc,
        Method::PUT,
        "/api/harness/profiles/gemini-gw/secret",
        Some(json!({ "api_key": "   " })),
        None,
    )
    .await;
    assert_eq!(st, 400, "{bad}");

    let (st, rotated) = call(
        &svc,
        Method::PUT,
        "/api/harness/profiles/gemini-gw/secret",
        Some(json!({ "api_key": KEY_2 })),
        None,
    )
    .await;
    assert_eq!(st, 200, "{rotated}");
    assert_eq!(rotated["has_credential"], true);
    assert!(!rotated.to_string().contains(KEY_2));

    // 6. Deleting profile cleans up secret & invalidates engine cache back to logged_out + empty models!
    assert_eq!(
        call(
            &svc,
            Method::DELETE,
            "/api/harness/profiles/gemini-gw",
            None,
            None
        )
        .await
        .0,
        204
    );
    let engines_2 = svc.json("/api/engines").await;
    let h2 = engines_2
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == "orbyn-harness")
        .unwrap();
    assert_eq!(h2["auth"], "logged_out");
    let models_2 = svc.json("/api/engines/orbyn-harness/models").await;
    assert_eq!(models_2["models"], json!([]));

    stop.cancel();
    task.abort();
}
