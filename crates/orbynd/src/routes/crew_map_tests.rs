//! The Map, message and fact routes over HTTP: empty views for an empty crew, bad input refused, open to a remote viewer (they only
//! read), and not there with the flag off. What each view holds is checked by the core tests (`crew::tests::flow_map`); the table,
//! credential and flag-off walks of `crew_tests.rs` cover these routes too, since they sit under `/api/crew`.

use serde_json::json;

use super::crew_tasks_tests::serve;

const PATHS: [&str; 3] = [
    "/api/crew/flow/map?crew=nobody",
    "/api/crew/flow/messages?crew=nobody",
    "/api/crew/flow/facts?crew=nobody",
];

#[tokio::test]
async fn an_empty_crew_has_empty_views_and_bad_input_is_refused() {
    let app = serve("map-empty", true, false).await;
    let (status, map) = app.get(PATHS[0]).await;
    assert_eq!(
        (status, map["nodes"].clone(), map["truncated"].clone()),
        (200, json!([]), json!(false))
    );
    let (status, messages) = app.get(PATHS[1]).await;
    assert_eq!((status, messages["total"].clone()), (200, json!(0)));
    let (status, facts) = app.get(PATHS[2]).await;
    assert_eq!((status, facts["facts"].clone()), (200, json!([])));
    for path in [
        "/api/crew/flow/map",
        "/api/crew/flow/map?crew=..%2Fetc",
        "/api/crew/flow/messages",
        "/api/crew/flow/messages?crew=crew-1&member=..%2Fx",
        "/api/crew/flow/messages?crew=crew-1&limit=0",
        "/api/crew/flow/messages?crew=crew-1&limit=201",
        "/api/crew/flow/messages?crew=crew-1&offset=abc",
        "/api/crew/flow/facts",
        "/api/crew/flow/facts?crew=a%20b",
    ] {
        let (status, body) = app.get(path).await;
        assert_eq!(status, 400, "{path}");
        assert_eq!(body["code"], "invalid_input", "{path}");
    }
}

#[tokio::test]
async fn a_remote_viewer_may_read_them_and_the_flag_off_hides_them() {
    let remote = serve("map-remote", true, true).await;
    for path in PATHS {
        let (status, _) = remote.get(path).await;
        assert_eq!(status, 200, "{path}");
    }
    let off = serve("map-off", false, false).await;
    let (_, unknown) = off.get("/api/crew-nothing").await;
    for path in PATHS {
        let (status, body) = off.get(path).await;
        assert_eq!(status, 404, "{path}");
        assert_eq!(body, unknown, "{path} answers as an absent route does");
    }
}

/// A GET never forces a probe of every engine: the route and the map read the registry's cached statuses.
#[test]
fn the_map_route_never_asks_the_registry_to_refresh() {
    let forced = ["statuses(", "true)"].concat();
    assert!(!include_str!("crew_map.rs").contains(&forced));
}

#[tokio::test]
async fn map_route_reports_worker_cumulative_tokens_and_null_for_lead() {
    use orbyn_contracts::ThreadUsage;
    use orbyn_core::store::{Admission, NewProject, NewThread};

    let app = serve("map-tokens", true, false).await;
    let project = app
        .core
        .store
        .add_project(NewProject {
            path: "/tmp/orbynd-map-tokens",
            name: "map-tokens",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    app.core.store.trust_project(&project.id, "tester").unwrap();
    let worker_thread = app
        .core
        .store
        .create_thread(NewThread {
            project_id: project.id,
            title: "worker".into(),
            engine: "claude".into(),
            model: None,
            cwd: "/tmp/orbynd-map-tokens".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = app
        .core
        .store
        .admit_run(Admission {
            thread_id: &worker_thread.id,
            prompt: "work",
            actor: "system:crew",
        })
        .unwrap();
    app.core.store.mark_starting(&run.id).unwrap();
    app.core.store.mark_running(&run.id).unwrap();
    app.core
        .store
        .record_usage(
            &run.id,
            &ThreadUsage {
                total_tokens: Some(150),
                context_window: None,
                raw: json!({ "input_tokens": 120, "output_tokens": 30 }),
            },
        )
        .unwrap();

    let (task, _) = super::crew_tasks_tests::seed_task(&app.core, "tokens");
    app.core
        .store
        .add_crew_run(&task, "lead-thread", "worker-01")
        .unwrap();
    app.core
        .store
        .set_crew_worker(&task, &worker_thread.id, "/tmp/orbynd-map-tokens", None)
        .unwrap();

    let (status, map) = app.get("/api/crew/flow/map?crew=crew-1").await;
    assert_eq!(status, 200, "{map}");
    let nodes = map["nodes"].as_array().unwrap();
    let lead = nodes.iter().find(|n| n["role"] == "lead").unwrap();
    assert_eq!(lead["tokens"], json!(null));

    let worker = nodes
        .iter()
        .find(|n| n["task"] == task)
        .expect("worker node present");
    assert_eq!(
        worker["tokens"],
        json!({
            "input": 120,
            "output": 30,
            "cached": null,
            "total": 150,
            "unit": "tokens"
        })
    );
}

async fn post_json(
    port: u16,
    path: &str,
    body: serde_json::Value,
    person_key: Option<&str>,
) -> (u16, serde_json::Value) {
    let url = format!("http://127.0.0.1:{port}{path}");
    let mut request = reqwest::Client::new()
        .post(url)
        .bearer_auth("token")
        .json(&body);
    if let Some(key) = person_key {
        request = request.header("x-orbyn-person", key);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn lane_message_send_route_enforces_person_key_local_only_preview_and_validation() {
    use super::crew_tasks_tests::{seed_task, serve_with};
    use crate::http::access::Access;

    // Flag off -> answers identically to an absent route.
    let off = serve("send-off", false, false).await;
    let (_, unknown) = off.get("/api/crew-nothing").await;
    let (status, body) = post_json(
        off.port,
        "/api/crew/flow/messages/send",
        json!({ "crew": "crew-1", "to": "worker-01", "body": "hi" }),
        None,
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(body, unknown);

    // Remote viewer -> 403 local_only.
    let remote = serve("send-remote", true, true).await;
    let (status, body) = post_json(
        remote.port,
        "/api/crew/flow/messages/send",
        json!({ "crew": "crew-1", "to": "worker-01", "body": "hi" }),
        None,
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(body["code"], "local_only");

    // Enforced Person route: missing or wrong x-orbyn-person -> 403 person_required.
    let app = serve_with(
        "send-person",
        true,
        false,
        Access::new("token", vec![], None).with_person_key(Some("right-key")),
    )
    .await;
    let (task, key_marker) = seed_task(&app.core, "send");
    app.core
        .store
        .add_crew_run(&task, "lead-thread", "worker-01")
        .unwrap();

    for bad_key in [None, Some("wrong-key")] {
        let (status, body) = post_json(
            app.port,
            "/api/crew/flow/messages/send",
            json!({ "crew": "crew-1", "to": "worker-01", "body": "hi" }),
            bad_key,
        )
        .await;
        assert_eq!(status, 403, "{bad_key:?}");
        assert_eq!(body["code"], "person_required");
    }

    // Valid send -> 200 with id, to, delivery, expected_delivery, label.
    let (status, body) = post_json(
        app.port,
        "/api/crew/flow/messages/send",
        json!({
            "crew": "crew-1",
            "to": "worker-01",
            "body": "Please double-check edge cases.",
            "kind": "handoff"
        }),
        Some("right-key"),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["to"], "worker-01");
    assert_eq!(body["delivery"], "held");
    assert_eq!(body["expected_delivery"], "next_turn");
    assert_eq!(body["label"], "Please double-check edge cases.");
    assert!(
        body["id"]
            .as_str()
            .is_some_and(|s| s.starts_with("sha256:"))
    );

    // Message list shows sender = "person".
    let (msg_status, msgs) = app.get("/api/crew/flow/messages?crew=crew-1").await;
    assert_eq!(msg_status, 200);
    assert_eq!(msgs["messages"][0]["from"], "person");
    assert_eq!(msgs["messages"][0]["to"], "worker-01");

    // Bad input / reserved target / H2 secret / H1 key leak -> 400 invalid_input.
    for bad_payload in [
        json!({ "crew": "crew-1", "to": "all", "body": "hi" }),
        json!({ "crew": "crew-1", "to": "core", "body": "hi" }),
        json!({ "crew": "crew-1", "to": "person", "body": "hi" }),
        json!({ "crew": "crew-1", "to": "worker-01", "body": "   " }),
        json!({ "crew": "crew-1", "to": "worker-01", "body": "sk-abcdefghijklmnopqrstuvwxyz0123" }),
        json!({ "crew": "crew-1", "to": "worker-01", "body": format!("run {key_marker}") }),
    ] {
        let (status, body) = post_json(
            app.port,
            "/api/crew/flow/messages/send",
            bad_payload.clone(),
            Some("right-key"),
        )
        .await;
        assert_eq!(status, 400, "{bad_payload}");
        assert_eq!(body["code"], "invalid_input", "{bad_payload}");
    }

    // Unknown member -> 404 not_found.
    let (status, body) = post_json(
        app.port,
        "/api/crew/flow/messages/send",
        json!({ "crew": "crew-1", "to": "worker-missing", "body": "hi" }),
        Some("right-key"),
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(body["code"], "not_found");

    // Ended/final task -> 409.
    app.core
        .store
        .move_crew_task(&task, "cancelled", None)
        .unwrap();
    let (status, _) = post_json(
        app.port,
        "/api/crew/flow/messages/send",
        json!({ "crew": "crew-1", "to": "worker-01", "body": "after end" }),
        Some("right-key"),
    )
    .await;
    assert_eq!(status, 409);
}
