//! Persistent memory HTTP integration tests: CRUD, filtering, approval,
//! 10-second Undo forget + restore, person-key enforcement, and unknown-field rejection.

use crate::support;

use serde_json::{Value, json};
use support::{Options, Service, TempDir};

async fn call(
    service: &Service,
    method: &str,
    path: &str,
    body: Option<Value>,
    with_person_key: bool,
) -> (u16, Value) {
    let mut request = service
        .client
        .request(method.parse().unwrap(), format!("{}{path}", service.url))
        .bearer_auth(&service.token);
    if with_person_key && let Some(key) = &service.person_key {
        request = request.header("x-orbyn-person", key);
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

#[tokio::test]
async fn memory_crud_filtering_approve_forget_and_restore() {
    let dir = TempDir::new();
    let service = Service::start(dir.path(), Options::default());
    let work = dir.path().join("alpha");
    std::fs::create_dir_all(&work).unwrap();
    let project_id = service.project(&work, true).await;

    // Starts empty.
    let empty = service.json("/api/memory").await;
    assert_eq!(empty["total_count"], 0);
    assert_eq!(empty["pending_count"], 0);
    assert_eq!(empty["mcp_running"], true);
    assert_eq!(empty["entries"], json!([]));

    // Create a project-scoped memory (user -> approved).
    let (status, proj) = service
        .send(
            "/api/memory",
            json!({
                "title": "Use cargo-remote",
                "lesson": "Never run cargo test on Mac for Linux suites.",
                "why": "Avoids OOM",
                "scope": "project",
                "project_id": project_id,
            }),
        )
        .await;
    assert_eq!(status, 201, "{proj}");
    let proj_id = proj["id"].as_str().unwrap().to_owned();
    assert_eq!(proj["status"], "approved");
    assert_eq!(proj["scope"], "project");
    assert_eq!(proj["project_id"], project_id);

    // Create a personal suggestion from an agent (saved_by != user -> pending).
    let (status, pending) = service
        .send(
            "/api/memory",
            json!({
                "title": "Keep diffs focused",
                "lesson": "Avoid running formatters across unrelated files.",
                "scope": "personal",
                "saved_by": "claude",
            }),
        )
        .await;
    assert_eq!(status, 201, "{pending}");
    let pending_id = pending["id"].as_str().unwrap().to_owned();
    assert_eq!(pending["status"], "pending");
    assert_eq!(pending["scope"], "personal");
    assert_eq!(pending["saved_by"], "claude");

    // Filtering by scope, project_id, saved_by, and q.
    let only_project = service
        .json(&format!(
            "/api/memory?scope=project&project_id={project_id}"
        ))
        .await;
    assert_eq!(only_project["entries"].as_array().unwrap().len(), 1);
    assert_eq!(only_project["entries"][0]["id"], proj_id);
    assert_eq!(only_project["pending_count"], 1);
    assert_eq!(only_project["total_count"], 2);

    let only_personal = service.json("/api/memory?scope=personal").await;
    assert_eq!(only_personal["entries"].as_array().unwrap().len(), 1);
    assert_eq!(only_personal["entries"][0]["id"], pending_id);

    let by_agent = service.json("/api/memory?saved_by=claude").await;
    assert_eq!(by_agent["entries"].as_array().unwrap().len(), 1);
    assert_eq!(by_agent["entries"][0]["id"], pending_id);

    let by_q = service.json("/api/memory?q=cargo-remote").await;
    assert_eq!(by_q["entries"].as_array().unwrap().len(), 1);
    assert_eq!(by_q["entries"][0]["id"], proj_id);

    // Get one entry.
    let fetched = service.json(&format!("/api/memory/{proj_id}")).await;
    assert_eq!(fetched["title"], "Use cargo-remote");

    // Approve pending entry.
    let (status, approved) = service
        .send(&format!("/api/memory/{pending_id}/approve"), json!({}))
        .await;
    assert_eq!(status, 200, "{approved}");
    assert_eq!(approved["status"], "approved");

    // Patch title & why.
    let (status, patched) = call(
        &service,
        "PATCH",
        &format!("/api/memory/{proj_id}"),
        Some(json!({ "title": "Use cargo-remote on Mac", "why": "Linux box runs full suite" })),
        true,
    )
    .await;
    assert_eq!(status, 200, "{patched}");
    assert_eq!(patched["title"], "Use cargo-remote on Mac");
    assert_eq!(patched["why"], "Linux box runs full suite");

    // Forget (soft-delete) and restore within 10s Undo.
    let (status, _) = call(
        &service,
        "DELETE",
        &format!("/api/memory/{proj_id}"),
        None,
        true,
    )
    .await;
    assert_eq!(status, 204);

    let (status, _) = call(
        &service,
        "GET",
        &format!("/api/memory/{proj_id}"),
        None,
        false,
    )
    .await;
    assert_eq!(status, 404);

    let (status, restored) = service
        .send(&format!("/api/memory/{proj_id}/restore"), json!({}))
        .await;
    assert_eq!(status, 200, "{restored}");
    assert_eq!(restored["id"], proj_id);
    assert_eq!(
        service.json(&format!("/api/memory/{proj_id}")).await["title"],
        "Use cargo-remote on Mac"
    );

    // Unknown fields on create and patch answer 400.
    let (status, bad_create) = service
        .send(
            "/api/memory",
            json!({
                "title": "X",
                "lesson": "Y",
                "scope": "personal",
                "extra_field": true,
            }),
        )
        .await;
    assert_eq!(status, 400, "{bad_create}");

    let (status, bad_patch) = call(
        &service,
        "PATCH",
        &format!("/api/memory/{proj_id}"),
        Some(json!({ "title": "Z", "unknown": 1 })),
        true,
    )
    .await;
    assert_eq!(status, 400, "{bad_patch}");

    service.stop().await;
}

#[tokio::test]
async fn memory_writes_require_person_key_and_reads_stay_local() {
    let dir = TempDir::new();
    let service = Service::start(
        dir.path(),
        Options {
            args: vec!["--parent-stdin".into()],
            env: vec![("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into())],
        },
    );
    assert!(service.person_key.is_some());

    // Read works without person key.
    let (status, _) = call(&service, "GET", "/api/memory", None, false).await;
    assert_eq!(status, 200);

    // Create fails with 403 person_required without person key.
    let (status, body) = call(
        &service,
        "POST",
        "/api/memory",
        Some(json!({
            "title": "T",
            "lesson": "L",
            "scope": "personal",
        })),
        false,
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "person_required");

    // Create succeeds with person key.
    let (status, created) = call(
        &service,
        "POST",
        "/api/memory",
        Some(json!({
            "title": "T",
            "lesson": "L",
            "scope": "personal",
            "saved_by": "claude",
        })),
        true,
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let id = created["id"].as_str().unwrap();

    // All other Person routes fail 403 person_required without person key.
    for (method, path, body) in [
        (
            "PATCH",
            format!("/api/memory/{id}"),
            Some(json!({ "title": "Updated" })),
        ),
        ("POST", format!("/api/memory/{id}/approve"), Some(json!({}))),
        ("DELETE", format!("/api/memory/{id}"), None),
        ("POST", format!("/api/memory/{id}/restore"), Some(json!({}))),
    ] {
        let (status, err) = call(&service, method, &path, body, false).await;
        assert_eq!(status, 403, "{method} {path}: {err}");
        assert_eq!(err["code"], "person_required", "{method} {path}: {err}");
    }

    service.stop().await;
}
