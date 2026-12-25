//! `POST /api/crew/autopilot/merge-queue/{id}/resolve` over HTTP: a person route an agent cannot reach, the Preview gate, the key,
//! a stale view and a person's reject. The rules and the lane are tested in `orbyn-core` (`crew/tests/forge_merge.rs`).

use orbyn_core::crew::changes::{STATE_CHANGING, changes_crew_state};
use orbyn_core::crew::fixtures;
use serde_json::json;

use super::crew_tasks_tests::{Served, seed_task, serve_with};
use crate::http::access::Access;

const PATH: &str = "/api/crew/autopilot/merge-queue/{id}/resolve";

fn resolve_path(id: &str) -> String {
    PATH.replace("{id}", id)
}

fn keyed(name: &str, preview: bool, remote: bool) -> impl Future<Output = Served> {
    serve_with(
        name,
        preview,
        remote,
        Access::new("token", vec![], None).with_person_key(Some("the-key")),
    )
}

#[tokio::test]
async fn the_resolve_route_is_a_person_route_an_agent_cannot_reach_and_needs_the_key() {
    assert!(changes_crew_state(&resolve_path("task-1")));
    assert!(STATE_CHANGING.contains(&("POST", PATH)));
    assert!(!changes_crew_state("/api/crew/autopilot/merge-queue"));

    let app = keyed("forge-resolve-key", true, false).await;
    let (task, _) = seed_task(&app.core, "forge");
    let revision = fixtures::forge_needs_person(&app.core, &task, "/repo", "the target base moved");
    let body = json!({ "action": "reject", "seen_revision": revision });
    let path = resolve_path(&task);
    let (status, _) = app
        .call_as("POST", &path, Some(body.clone()), None, Some("the-key"))
        .await;
    assert_eq!(status, 401, "the service token comes first");
    for key in [None, Some("wrong")] {
        let (status, reply) = app.post_json_person(&path, body.clone(), key).await;
        assert_eq!((status, &reply["code"]), (403, &json!("person_required")));
    }
    assert!(fixtures::audit_actions(&app.core, "crew.merge.forge").is_empty());
    let queue = app.get("/api/crew/autopilot/merge-queue").await.1;
    assert_eq!(
        queue["entries"][0]["state"], "blocked",
        "every refused call left it as it was"
    );
    assert_eq!(queue["entries"][0]["forge"]["phase"], "needs_person");
    assert_eq!(queue["entries"][0]["forge"]["revision"], revision);
}

#[tokio::test]
async fn a_stale_view_is_409_and_a_person_rejects_with_the_key() {
    let app = keyed("forge-resolve-act", true, false).await;
    let (task, _) = seed_task(&app.core, "forge");
    let revision = fixtures::forge_needs_person(&app.core, &task, "/repo", "the target base moved");
    let path = resolve_path(&task);
    let (status, reply) = app
        .post_json_person(
            &path,
            json!({ "action": "reject", "seen_revision": revision + 1 }),
            Some("the-key"),
        )
        .await;
    assert_eq!((status, &reply["code"]), (409, &json!("stale")), "{reply}");
    for bad in [
        json!({ "action": "merge", "seen_revision": revision }),
        json!({ "action": "reject" }),
        json!({}),
    ] {
        let (status, _) = app.post_json_person(&path, bad, Some("the-key")).await;
        assert_eq!(status, 400);
    }
    assert!(fixtures::audit_actions(&app.core, "crew.merge.forge").is_empty());
    let (status, reply) = app
        .post_json_person(
            &path,
            json!({ "action": "reject", "seen_revision": revision }),
            Some("the-key"),
        )
        .await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(
        (reply["outcome"].clone(), reply["phase"].clone()),
        (json!("rejected"), json!("rejected"))
    );
    assert_eq!(
        fixtures::audit_actions(&app.core, "crew.merge.forge"),
        ["crew.merge.forge.resolve"]
    );
    let queue = app.get("/api/crew/autopilot/merge-queue").await.1;
    assert_eq!(
        queue["entries"],
        json!([]),
        "a rejected entry is out of the queue"
    );
    let (status, reply) = app
        .post_json_person(
            &path,
            json!({ "action": "reject", "seen_revision": revision + 1 }),
            Some("the-key"),
        )
        .await;
    assert_eq!(
        (status, &reply["code"]),
        (409, &json!("stale")),
        "no longer waiting"
    );
}
