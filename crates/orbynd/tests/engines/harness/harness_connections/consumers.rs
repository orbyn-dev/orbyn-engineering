//! A real daemon, private profile and synthetic provider. Only key-generation
//! numbers are recorded, never the Authorization header.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::super::harness_coding::init_repo_with;
use super::super::routing_mock::{is_probe_req, openai_text_step, probe_reply};
use super::*;

const FIRST: &str = "test-only-consumer-first";
const SECOND: &str = "test-only-consumer-second";
const OTHER: &str = "test-only-consumer-other";
const MODEL: &str = "selected";

async fn provider() -> (LoopbackProviderServer, Arc<Mutex<Vec<u8>>>) {
    let generations = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&generations);
    let server = LoopbackProviderServer::start_observing_auth(
        |_, req| {
            if is_probe_req(req) {
                return probe_reply(req);
            }
            openai_text_step(
                "fixture",
                "received",
                json!({"prompt_tokens": 4, "completion_tokens": 2, "total_tokens": 6}),
            )
        },
        move |auth| {
            let generation = match auth.strip_prefix("Bearer ") {
                Some(FIRST) => 1,
                Some(SECOND) => 2,
                _ => 0,
            };
            seen.lock().unwrap().push(generation);
        },
    )
    .await;
    (server, generations)
}

fn start(dir: &TempDir) -> Service {
    Service::start(
        &dir.path().join("data"),
        Options {
            args: Vec::new(),
            env: vec![
                ("ORBYN_HARNESS_BETA".into(), "1".into()),
                ("ORBYN_E2E_MEMORY_CREDENTIALS".into(), "1".into()),
                ("ORBYN_E2E_KEYCHAIN_UNAVAILABLE".into(), "1".into()),
            ],
        },
    )
}

fn assert_redacted(value: &Value) {
    let serialized = value.to_string();
    assert!(
        !serialized.contains(FIRST) && !serialized.contains(SECOND) && !serialized.contains(OTHER)
    );
}

async fn save(svc: &Service, server: &LoopbackProviderServer, id: &str, key: &str) -> Value {
    let mut spec = local_payload(id, id, &server.url(""));
    spec["auth_mode"] = json!("bearer_key");
    spec["api_key"] = json!(key);
    spec["expected_revision"] = json!(0);
    spec["allowed_models"] = json!(["local-default-model", MODEL]);
    let (status, saved) = post_profile(svc, spec, svc.person_key.as_deref()).await;
    assert_redacted(&saved);
    assert_eq!(status, 200);
    assert_eq!(saved["credential_status"], "available");
    saved
}

fn bound_probe(profile: &Value, tools: bool) -> Value {
    json!({
        "model_id": MODEL,
        "allow_metered_text_probe": !tools,
        "allow_metered_tool_probe": tools,
        "expected": {
            "revision": profile["revision"],
            "probe_generation": profile["probe_generation"],
            "capability_version": profile["capabilities"]["version"]
        }
    })
}

async fn probe(svc: &Service, profile: &Value, tools: bool) -> Value {
    let (status, result) = test_probe(
        svc,
        "primary",
        bound_probe(profile, tools),
        svc.person_key.as_deref(),
    )
    .await;
    assert_redacted(&result);
    assert_eq!(status, 200);
    assert_eq!(result["model_id"], MODEL);
    let expected = if tools {
        "tools_verified"
    } else {
        "text_verified"
    };
    assert_eq!(result["status"], expected);
    assert_eq!(result["verification"], expected);
    let updated = &result["profile"];
    assert_eq!(updated["verification"], "configured");
    assert_eq!(updated["tools_permitted"], false);
    assert_eq!(updated["model_evidence"][MODEL]["verification"], expected);
    updated.clone()
}

async fn rotate(svc: &Service, profile: &Value) -> Value {
    let (status, rotated) = call(
        svc,
        Method::PUT,
        "/api/harness/profiles/primary/secret",
        Some(json!({"api_key": SECOND, "expected_revision": profile["revision"]})),
        svc.person_key.as_deref(),
    )
    .await;
    assert_redacted(&rotated);
    assert_eq!(status, 200);
    assert!(rotated["revision"].as_u64().unwrap() > profile["revision"].as_u64().unwrap());
    assert_eq!(rotated["credential_status"], "available");
    assert_eq!(rotated["verification"], "configured");
    assert_eq!(rotated["tools_permitted"], false);
    assert!(rotated["model_evidence"].get(MODEL).is_none());
    rotated
}

async fn select(svc: &Service, scope: Value) {
    let mut choice = scope;
    choice["profile_id"] = json!("primary");
    choice["model_override"] = json!(MODEL);
    assert_eq!(put_eff(svc, choice, svc.person_key.as_deref()).await.0, 200);
}

async fn assert_scope(svc: &Service, query: &str, kind: &str, profile: &Value, proof: &str) {
    let (status, body) = get_eff(svc, query).await;
    assert_redacted(&body);
    assert_eq!(status, 200);
    let selected = &body["effective"];
    assert_eq!(selected["source_scope"]["kind"], kind);
    assert_eq!(selected["profile_id"], profile["profile_id"]);
    assert_eq!(selected["model_id"], MODEL);
    assert_eq!(selected["revision"], profile["revision"]);
    assert_eq!(selected["verification"], proof);
    assert_eq!(selected["tools_permitted"], proof == "tools_verified");
}

#[tokio::test]
async fn selected_model_probes_and_worker_proof_follow_rotation_across_restart() {
    let dir = TempDir::new();
    let (server, generations) = provider().await;
    let svc = start(&dir);
    let profile = save(&svc, &server, "primary", FIRST).await;
    select(
        &svc,
        json!({"project_id":"repo","worker_preset":"reviewer"}),
    )
    .await;
    let query = "?project_id=repo&worker_preset=reviewer";
    let svc = svc.restart();
    assert_eq!(server.request_count(), 0);
    let text = probe(&svc, &profile, false).await;
    assert_scope(&svc, query, "crew_worker", &text, "text_verified").await;
    let tools = probe(&svc, &text, true).await;
    assert_scope(&svc, query, "crew_worker", &tools, "tools_verified").await;
    let requests = server.post_requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].body.get("tools").is_none());
    assert!(requests[1].body["tools"].is_array());
    for request in requests {
        assert_eq!(request.path, "/v1/chat/completions");
        assert_redacted(&request.body);
        assert_eq!(request.body["model"], MODEL);
    }
    // Each explicit probe lists models and sends one synthetic completion.
    assert_eq!(*generations.lock().unwrap(), [1, 1, 1, 1]);
    let rotated = rotate(&svc, &tools).await;
    let svc = svc.restart();
    assert_scope(&svc, query, "crew_worker", &rotated, "configured").await;
    let (status, error) = test_probe(
        &svc,
        "primary",
        bound_probe(&tools, true),
        svc.person_key.as_deref(),
    )
    .await;
    assert_redacted(&error);
    assert_eq!(status, 400);
    assert_eq!(server.request_count(), 4);
    let fresh = probe(&svc, &rotated, false).await;
    assert_scope(&svc, query, "crew_worker", &fresh, "text_verified").await;
    assert_eq!(*generations.lock().unwrap(), [1, 1, 1, 1, 2, 2]);
    svc.stop().await;
}

#[tokio::test]
async fn chat_and_scheduled_runs_use_the_scoped_key_with_identical_model_names() {
    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    init_repo_with(&repo, "local credential routing fixture");
    let (server, generations) = provider().await;
    let (fallback, fallback_auth) = provider().await;
    let svc = start(&dir);
    let project = svc.project(&repo, true).await;
    let profile = save(&svc, &server, "primary", FIRST).await;
    let other = save(&svc, &fallback, "other", OTHER).await;
    assert_eq!(
        put_eff(
            &svc,
            json!({"profile_id":"other","model_override":MODEL}),
            svc.person_key.as_deref()
        )
        .await
        .0,
        200
    );
    select(&svc, json!({"project_id":project})).await;
    let (status, task) = svc
        .send(
            "/api/tasks",
            json!({
                "project_id":project,"name":"Credential fixture","prompt":"Summarize",
                "engine":"orbyn-harness","schedule":{"kind":"webhook"}
            }),
        )
        .await;
    assert_eq!(status, 200);
    let id = task["id"].as_str().unwrap();
    select(&svc, json!({"project_id":project,"schedule_id":id})).await;
    let svc = svc.restart();
    assert_scope(
        &svc,
        &format!("?project_id={project}"),
        "project",
        &profile,
        "configured",
    )
    .await;
    let thread = svc.thread(&project, "orbyn-harness").await;
    svc.admit(&thread, "Reply once").await;
    assert_eq!(svc.finished(&thread).await, "completed");
    assert_eq!(*generations.lock().unwrap(), [1]);
    let rotated = rotate(&svc, &profile).await;
    // Remove the project override so the task must beat a different global provider.
    assert_eq!(
        put_eff(
            &svc,
            json!({"project_id":project,"profile_id":null}),
            svc.person_key.as_deref()
        )
        .await
        .0,
        200
    );
    let svc = svc.restart();
    assert_scope(
        &svc,
        &format!("?project_id={project}"),
        "global",
        &other,
        "configured",
    )
    .await;
    assert_scope(
        &svc,
        &format!("?project_id={project}&schedule_id={id}"),
        "scheduled_task",
        &rotated,
        "configured",
    )
    .await;
    let (status, started) = svc.send(&format!("/api/tasks/{id}/run"), json!({})).await;
    assert_eq!(status, 202);
    let thread = started["thread_id"].as_str().unwrap();
    crate::support::poll_until(Duration::from_secs(120), || async {
        (server.post_requests().len() >= 2 || !fallback_auth.lock().unwrap().is_empty())
            .then_some(())
    })
    .await
    .expect("scheduled run never reached a provider");
    assert_eq!(svc.finished(thread).await, "completed");
    assert_eq!(fallback.request_count(), 0);
    assert!(fallback_auth.lock().unwrap().is_empty());
    assert_eq!(*generations.lock().unwrap(), [1, 2]);
    let requests = server.post_requests();
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert_redacted(&request.body);
        assert_eq!(request.body["model"], MODEL);
        assert_eq!(request.body["stream"], true);
    }
    svc.stop().await;
}
