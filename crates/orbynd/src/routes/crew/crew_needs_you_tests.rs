//! The Crew "needs you" inbox over HTTP: an empty inbox, a stored task as one item, a dismissal that hides only that item, bad
//! input refused, a remote viewer reading but not dismissing, and the flag off hiding both routes. The table, credential and
//! flag-off walks of `crew_tests.rs` cover the routes too, since they sit under `/api/crew`.

use orbyn_contracts::{CrewId, CrewMember, CrewObject, CrewRole, CrewTimestamp, CrewToken};
use orbyn_core::crew::Stamper;
use orbyn_core::crew::changes::changes_crew_state;
use serde_json::{Value, json};

use super::crew_tasks_tests::{seed_task, serve, serve_with};
use crate::http::access::Access;

async fn post(app: &super::crew_tasks_tests::Served, path: &str, body: Value) -> (u16, Value) {
    app.post_json(path, body).await
}

#[tokio::test]
async fn an_empty_inbox_answers_and_bad_input_is_refused() {
    let app = serve("needs-you-empty", true, false).await;
    let (status, list) = app.get("/api/crew/needs-you").await;
    assert_eq!(status, 200);
    assert_eq!(list, json!({ "items": [], "count": 0 }));

    for (body, want) in [
        (json!({ "kind": "nowhere", "id": "x" }), 400),
        (json!({ "kind": "manual_check", "id": "x" }), 400),
        (json!({ "kind": "task_needs_person", "id": "x" }), 400),
        (json!({ "id": "x" }), 400),
        (json!({ "kind": "could_not_start" }), 400),
        (json!({ "kind": "could_not_start", "id": "../x" }), 400),
        (
            json!({ "kind": "could_not_start", "id": "no-such-task" }),
            404,
        ),
    ] {
        let (status, answer) = post(&app, "/api/crew/needs-you/dismiss", body.clone()).await;
        assert_eq!(status, want, "{body}: {answer}");
        if want == 400 {
            assert_eq!(answer["code"], "invalid_input", "{body}");
        } else {
            assert_eq!(answer["code"], "not_found", "{body}");
        }
    }
}

#[tokio::test]
async fn a_stored_task_is_an_item_and_dismiss_hides_it() {
    let app = serve("needs-you-task", true, false).await;
    let (task, key_text) = seed_task(&app.core, "needs-you");
    app.core
        .store
        .add_crew_run(&task, "lead-1", "member-01")
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "needs_person", None)
        .unwrap();

    let (status, list) = app.get("/api/crew/needs-you").await;
    assert_eq!(status, 200);
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item["id"], task.as_str());
    assert_eq!(item["kind"], "could_not_start");
    assert_eq!(item["dismissible"], true);
    assert!(item["reason"].as_str().is_some_and(|r| !r.is_empty()));
    assert!(!list.to_string().contains(&key_text), "the key's check");

    let (status, done) = post(
        &app,
        "/api/crew/needs-you/dismiss",
        json!({ "kind": "could_not_start", "id": task }),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(done, json!({ "dismissed": true }));
    let (_, list) = app.get("/api/crew/needs-you").await;
    assert_eq!(list["items"], json!([]));
    // The same dismissal again is idempotent.
    let (status, done) = post(
        &app,
        "/api/crew/needs-you/dismiss",
        json!({ "kind": "could_not_start", "id": task }),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(done, json!({ "dismissed": true }));
}

#[tokio::test]
async fn a_remote_viewer_may_read_needs_you() {
    let remote = serve("needs-you-remote", true, true).await;
    let (status, _) = remote.get("/api/crew/needs-you").await;
    assert_eq!(status, 200);
}

/// The Autopilot digest's `needs_person` count is this read's count over HTTP: an empty day, a task waiting on a person,
/// and the same day after that wait was dismissed. The digest's own bounds still refuse a bad window.
#[tokio::test]
async fn the_digest_needs_person_count_is_this_read() {
    let app = serve("needs-you-digest", true, false).await;
    let (status, digest) = app.get("/api/crew/autopilot/digest").await;
    assert_eq!(status, 200);
    assert_eq!(digest["needs_person"], 0);
    assert_eq!(digest["quiet"], true);
    let (_, empty) = app.get("/api/crew/needs-you").await;
    assert_eq!(empty["count"], 0);

    let (task, _) = seed_task(&app.core, "needs-you-digest");
    app.core
        .store
        .add_crew_run(&task, "lead-1", "member-01")
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "needs_person", None)
        .unwrap();
    let (_, list) = app.get("/api/crew/needs-you").await;
    assert_eq!(list["count"], 1);
    let (status, digest) = app.get("/api/crew/autopilot/digest").await;
    assert_eq!(status, 200);
    assert_eq!(digest["needs_person"], list["count"]);
    assert_eq!(digest["quiet"], false);

    let (status, _) = post(
        &app,
        "/api/crew/needs-you/dismiss",
        json!({ "kind": "could_not_start", "id": task }),
    )
    .await;
    assert_eq!(status, 200);
    let (_, list) = app.get("/api/crew/needs-you").await;
    assert_eq!(list["count"], 0);
    let (status, digest) = app.get("/api/crew/autopilot/digest").await;
    assert_eq!(status, 200);
    assert_eq!(digest["needs_person"], list["count"]);
    assert_eq!(
        digest["quiet"], true,
        "a dismissed wait is not something to say"
    );

    let (status, body) = app.get("/api/crew/autopilot/digest?hours=0").await;
    assert_eq!(status, 400);
    assert_eq!(body["code"], "invalid_input");
}

#[tokio::test]
async fn needs_you_answer_requires_person_key_local_only_preview_and_delivers_answer() {
    assert!(changes_crew_state("/api/crew/needs-you/answer"));

    // Person key enforcement: token alone is 403 person_required; no token is 401.
    let guarded = serve_with(
        "needs-you-answer-key",
        true,
        false,
        Access::new("token", vec![], None).with_person_key(Some("the-key")),
    )
    .await;
    let payload = json!({
        "question_id": format!("sha256:{}", "a".repeat(64)),
        "answer": "Option A",
    });
    let url = format!(
        "http://127.0.0.1:{}/api/crew/needs-you/answer",
        guarded.port
    );
    let client = reqwest::Client::new();
    let res = client
        .post(&url)
        .bearer_auth("token")
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 403);
    assert_eq!(
        res.json::<Value>().await.unwrap()["code"],
        "person_required"
    );

    let res = client
        .post(&url)
        .bearer_auth("token")
        .header("x-orbyn-person", "wrong")
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 403);
    assert_eq!(
        res.json::<Value>().await.unwrap()["code"],
        "person_required"
    );

    let res = client.post(&url).json(&payload).send().await.unwrap();
    assert_eq!(res.status().as_u16(), 401);

    // Remote viewer is refused with 403 local_only; Preview off returns 404 not_found.
    let remote = serve("needs-you-answer-remote", true, true).await;
    let (status, body) = post(&remote, "/api/crew/needs-you/answer", payload.clone()).await;
    assert_eq!(status, 403);
    assert_eq!(body["code"], "local_only");

    let off = serve("needs-you-answer-off", false, false).await;
    let (status, body) = post(&off, "/api/crew/needs-you/answer", payload.clone()).await;
    assert_eq!(status, 404);
    assert_eq!(body["code"], "not_found");

    // Live answer flow over HTTP.
    let app = serve("needs-you-answer-live", true, false).await;
    let (task_id, _) = seed_task(&app.core, "answer-http");
    app.core
        .store
        .add_crew_run(&task_id, "lead-1", "worker-01")
        .unwrap();
    app.core
        .store
        .move_crew_task(&task_id, "routed", None)
        .unwrap();
    app.core
        .store
        .move_crew_task(&task_id, "running", None)
        .unwrap();
    let task = app.core.store.crew_task(&task_id).unwrap().unwrap();
    let stamper = Stamper {
        crew_id: CrewId::new(task.crew_id.clone()).unwrap(),
        engine: CrewToken::new("claude").unwrap(),
        member: CrewMember::new("worker-01").unwrap(),
        now: CrewTimestamp::new("2026-11-12T10:01:00Z").unwrap(),
    };
    let q_msg = stamper
        .message(
            &json!({
                "to": "lead",
                "kind": "question",
                "body": "Which port should the server bind?",
            }),
            &CrewId::new(task.run_id.clone()).unwrap(),
            CrewRole::Worker,
        )
        .unwrap();
    let qid = q_msg.id.as_str().to_owned();
    app.core
        .store
        .add_crew_member_object(&task_id, &CrewObject::Message(q_msg))
        .unwrap();

    let (status, list) = app.get("/api/crew/needs-you").await;
    assert_eq!(status, 200);
    assert_eq!(list["count"], 1);
    assert_eq!(list["items"][0]["question_id"], qid);
    assert_eq!(list["items"][0]["worker_role"], "worker-01");
    assert_eq!(
        list["items"][0]["question"],
        "Which port should the server bind?"
    );

    // Blank reply refused 400.
    let (status, bad) = post(
        &app,
        "/api/crew/needs-you/answer",
        json!({ "question_id": qid, "answer": "   " }),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(bad["code"], "invalid_input");

    // Unknown question_id refused 404.
    let (status, missing) = post(
        &app,
        "/api/crew/needs-you/answer",
        json!({ "question_id": format!("sha256:{}", "b".repeat(64)), "answer": "8080" }),
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(missing["code"], "not_found");

    // Valid reply succeeds and removes item from Needs you.
    let (status, done) = post(
        &app,
        "/api/crew/needs-you/answer",
        json!({ "question_id": qid, "answer": "Bind 127.0.0.1:8080" }),
    )
    .await;
    assert_eq!(status, 200, "{done}");
    assert!(done["message_id"].as_str().unwrap().starts_with("sha256:"));
    assert_eq!(done["delivery"], "held");

    let (_, after) = app.get("/api/crew/needs-you").await;
    assert_eq!(after["count"], 0);
}

#[tokio::test]
async fn stale_dismiss_returns_409_and_version_is_exposed() {
    let app = serve("needs-you-stale-http", true, false).await;
    let (task, _) = seed_task(&app.core, "needs-you-stale");
    app.core
        .store
        .add_crew_run(&task, "lead-1", "member-01")
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "needs_person", None)
        .unwrap();

    let (status, list) = app.get("/api/crew/needs-you").await;
    assert_eq!(status, 200);
    let item = &list["items"][0];
    let since = item["since"].as_str().unwrap().to_owned();
    let version = item["version"].as_str().unwrap().to_owned();
    assert_eq!(version, format!("v1:could_not_start:{task}:{since}"));

    // Mismatched expected_version returns 409 stale and leaves the item untouched.
    let (status, body) = post(
        &app,
        "/api/crew/needs-you/dismiss",
        json!({
            "kind": "could_not_start",
            "id": task,
            "expected_since": since,
            "expected_version": "v1:could_not_start:stale:2020-01-01T00:00:00Z",
        }),
    )
    .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["code"], "stale");

    // Matching tokens succeed with 200.
    let (status, done) = post(
        &app,
        "/api/crew/needs-you/dismiss",
        json!({
            "kind": "could_not_start",
            "id": task,
            "expected_since": since,
            "expected_version": version,
        }),
    )
    .await;
    assert_eq!(status, 200, "{done}");
    assert_eq!(done, json!({ "dismissed": true }));

    // Second client sending the same tokens gets 409 stale.
    let (status, second) = post(
        &app,
        "/api/crew/needs-you/dismiss",
        json!({
            "kind": "could_not_start",
            "id": task,
            "expected_since": since,
            "expected_version": version,
        }),
    )
    .await;
    assert_eq!(status, 409, "{second}");
    assert_eq!(second["code"], "stale");
}
