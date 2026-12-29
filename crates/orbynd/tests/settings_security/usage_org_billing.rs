//! End-to-end HTTP tests for optional organization billing reconciliation routes:
//! - `GET /api/usage/billing/org`
//! - `PUT /api/usage/billing/org/{provider}`
//! - `DELETE /api/usage/billing/org/{provider}`
//! - `GET /api/usage/billing/org/{provider}/reconcile`

use std::collections::HashMap;
use std::sync::Arc;

use axum::Router;
use axum::extract::Query;
use axum::http::HeaderMap;
use axum::routing::get;
use orbyn_core::store::{NewUsageRequest, Store};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Barrier;

use crate::support::{Options, Service, TempDir};

const TEST_ADMIN_KEY: &str = "sk-admin-orbynd-SECRET-424242";

fn req(service: &Service, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
    let mut builder = service
        .client
        .request(method, format!("{}{path}", service.url))
        .bearer_auth(&service.token);
    if let Some(key) = &service.person_key {
        builder = builder.header("x-orbyn-person", key);
    }
    builder
}

fn start_with_memory_keychain(dir: &TempDir) -> Service {
    Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![("ORBYN_E2E_MEMORY_CREDENTIALS".into(), "1".into())],
            ..Options::default()
        },
    )
}

async fn start_fake_openai_server(cost_gate: Option<Arc<Barrier>>) -> String {
    let d: i64 = 1_791_590_400; // 2026-10-10T00:00:00Z
    let app = Router::new()
        .route(
            "/v1/organization/usage/completions",
            get(move |headers: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
                let auth = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default();
                if auth != format!("Bearer {TEST_ADMIN_KEY}") {
                    return (
                        axum::http::StatusCode::UNAUTHORIZED,
                        axum::Json(json!({ "error": format!("bad key {TEST_ADMIN_KEY}") })),
                    );
                }
                let raw = if q.get("page").map(String::as_str) == Some("p2") {
                    format!(r#"{{"data":[{{"start_time":{d},"results":[{{"input_tokens":300,"input_cached_tokens":0,"output_tokens":200}}]}}],"has_more":false}}"#)
                } else {
                    format!(r#"{{"data":[{{"start_time":{d},"results":[{{"input_tokens":700,"input_cached_tokens":100,"output_tokens":300}}]}}],"has_more":true,"next_page":"p2"}}"#)
                };
                (axum::http::StatusCode::OK, axum::Json(serde_json::from_str::<Value>(&raw).unwrap()))
            }),
        )
        .route(
            "/v1/organization/costs",
            get(move || {
                let gate = cost_gate.clone();
                async move {
                    if let Some(gate) = gate {
                        gate.wait().await;
                        gate.wait().await;
                    }
                    let raw = format!(r#"{{"data":[{{"start_time":{d},"results":[{{"amount":{{"value":1.5,"currency":"usd"}}}}]}}],"has_more":false}}"#);
                    axum::Json(serde_json::from_str::<Value>(&raw).unwrap())
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn usage_org_billing_connect_reconcile_and_disconnect_via_http() {
    let dir = TempDir::new();
    let service = start_with_memory_keychain(&dir);
    let store = Store::open(&dir.path().join("data/orbyn.sqlite3"), "fixture").unwrap();

    // Seed one local OpenAI/Codex billable request on 2026-10-10 (1,000 tokens, $0.90 USD).
    store
        .record_usage_request(&NewUsageRequest {
            request_key: "http-org-test-1".to_owned(),
            workspace: None,
            account: "local".to_owned(),
            harness: "codex".to_owned(),
            backend: Some("openai".to_owned()),
            endpoint: None,
            runtime_version: None,
            session: Some("sess-1".to_owned()),
            run: Some("run-1".to_owned()),
            bot: Some("bot-alpha".to_owned()),
            attempt: 1,
            request_id: Some("req-1".to_owned()),
            sequence: 1,
            at: "2026-10-10T12:00:00Z".to_owned(),
            day: "2026-10-10".to_owned(),
            evidence: "provider_response".to_owned(),
            activity: "user".to_owned(),
            model: Some("gpt-4o".to_owned()),
            tier: "standard".to_owned(),
            input_tokens: Some(600),
            output_tokens: Some(400),
            cache_read_tokens: None,
            cache_write_tokens: None,
            prompt_tokens: None,
            reasoning_tokens: None,
            reasoning_in_output: false,
            total_tokens: Some(1000),
            semantics: "delta".to_owned(),
            operation: "billable".to_owned(),
            replaces_key: None,
            reported_cost: Some(0.9),
            reported_currency: Some("USD".to_owned()),
            parent_key: None,
            overlap: "none".to_owned(),
            raw_usage: None,
        })
        .unwrap();

    // 1. Overview lists supported & unsupported providers cleanly.
    let overview = service.json("/api/usage/billing/org").await;
    assert_eq!(overview["connections"].as_array().unwrap().len(), 2);
    let deepseek = overview["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["provider"] == "deepseek")
        .expect("deepseek capability");
    assert_eq!(deepseek["supported"], false);
    assert_eq!(deepseek["status"], "unsupported");

    // 2. Unsupported provider PUT returns 400 unsupported_provider.
    let bad = req(
        &service,
        reqwest::Method::PUT,
        "/api/usage/billing/org/deepseek",
    )
    .json(&json!({ "admin_api_key": "sk-unused" }))
    .send()
    .await
    .unwrap();
    assert_eq!(bad.status().as_u16(), 400);

    // 3. Connect OpenAI pointing at fake local HTTP server.
    let fake_base = start_fake_openai_server(None).await;
    let connect_res = req(
        &service,
        reqwest::Method::PUT,
        "/api/usage/billing/org/openai",
    )
    .json(&json!({
        "admin_api_key": TEST_ADMIN_KEY,
        "org_id": "org-http-1",
        "label": "Test Org",
        "base_url": fake_base
    }))
    .send()
    .await
    .unwrap();
    assert_eq!(connect_res.status().as_u16(), 200);
    let connect_text = connect_res.text().await.unwrap();
    assert!(!connect_text.contains(TEST_ADMIN_KEY));
    let connect_json: Value = serde_json::from_str(&connect_text).unwrap();
    assert_eq!(connect_json["status"], "connected");

    // 4. Reconcile fetches 2 usage pages + 1 cost page and computes buckets.
    let report = service
        .json("/api/usage/billing/org/openai/reconcile?since=2026-10-10&until=2026-10-11")
        .await;
    let report_text = report.to_string();
    assert!(!report_text.contains(TEST_ADMIN_KEY));
    assert!(!report_text.contains("bot-alpha"));
    assert_eq!(report["org_statement"]["usage_pages_fetched"], 2);
    assert_eq!(report["org_statement"]["tokens"], 1500);
    assert_eq!(report["local_summary"]["tokens"], 1000);
    assert_eq!(report["matched"]["tokens"], 1000);
    assert_eq!(report["unmatched_external"]["tokens"], 500);
    assert_eq!(report["delayed"]["tokens"], 0);

    // 5. Upstream 401 maps to HTTP 502 (never 401/403) with org_billing_auth_failed and no key leak.
    let bad_key = "sk-admin-wrong-SECRET-999";
    let rebind = req(
        &service,
        reqwest::Method::PUT,
        "/api/usage/billing/org/openai",
    )
    .json(&json!({ "admin_api_key": bad_key, "base_url": fake_base }))
    .send()
    .await
    .unwrap();
    assert_eq!(rebind.status().as_u16(), 200);
    let auth_fail = service
        .get("/api/usage/billing/org/openai/reconcile?since=2026-10-10&until=2026-10-11")
        .send()
        .await
        .unwrap();
    assert_eq!(auth_fail.status().as_u16(), 502);
    let auth_text = auth_fail.text().await.unwrap();
    assert!(!auth_text.contains(bad_key) && !auth_text.contains(TEST_ADMIN_KEY));
    assert!(auth_text.contains("org_billing_auth_failed"));

    // 6. Disconnect deletes secret; subsequent reconcile returns 404 not_connected.
    let del_res = req(
        &service,
        reqwest::Method::DELETE,
        "/api/usage/billing/org/openai",
    )
    .send()
    .await
    .unwrap();
    assert_eq!(del_res.status().as_u16(), 200);
    let after = service
        .get("/api/usage/billing/org/openai/reconcile?since=2026-10-10&until=2026-10-11")
        .send()
        .await
        .unwrap();
    assert_eq!(after.status().as_u16(), 404);
}

#[tokio::test]
async fn disconnect_during_cost_fetch_returns_conflict_without_a_statement() {
    let dir = TempDir::new();
    let service = start_with_memory_keychain(&dir);
    let gate = Arc::new(Barrier::new(2));
    let base = start_fake_openai_server(Some(Arc::clone(&gate))).await;
    let path = "/api/usage/billing/org/openai";
    req(&service, reqwest::Method::PUT, path)
        .json(&json!({ "admin_api_key": TEST_ADMIN_KEY, "base_url": base }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Hold the last provider page until a second client disconnects.
    let read = service.get(&format!("{path}/reconcile")).send();
    let disconnect = async {
        gate.wait().await;
        req(&service, reqwest::Method::DELETE, path)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        gate.wait().await;
    };
    let (response, ()) = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        tokio::join!(read, disconnect)
    })
    .await
    .expect("provider fetch and disconnect should both finish");
    let response = response.unwrap();
    assert_eq!(response.status().as_u16(), 409);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "org_billing_connection_changed");
    assert!(body.get("org_statement").is_none());
    assert!(!body.to_string().contains(TEST_ADMIN_KEY));
}
