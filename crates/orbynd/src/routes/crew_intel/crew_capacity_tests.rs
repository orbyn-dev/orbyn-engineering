//! The capacity routes over HTTP: the two reads answer a local caller and are hidden with the flag off; the two writes also
//! refuse a remote viewer and a request with no token. Rules and storage are tested in `orbyn-core`.

use std::ops::Deref;

use orbyn_core::crew::changes::changes_crew_state;
use orbyn_core::crew::fixtures;
use serde_json::{Value, json};

use super::crew_tasks_tests::seed_task;
use super::fixture;
use crate::http::access::Access;

const SETTINGS: &str = "/api/crew/capacity/settings";
const TASK: &str = "/api/crew/capacity/tasks/t-1";

struct Served {
    inner: fixture::Served,
}

impl Deref for Served {
    type Target = fixture::Served;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

async fn serve(name: &str, preview: bool, remote: bool) -> Served {
    serve_with(name, preview, remote, fixture::default_access()).await
}

/// As [`serve`], with the caller's access: a test of a `Person` route gives it a person key and no development override.
async fn serve_with(name: &str, preview: bool, remote: bool, access: Access) -> Served {
    let inner =
        fixture::serve_crew_with(&format!("orbynd-capacity-{name}"), preview, remote, access);
    Served { inner }
}

impl Served {
    async fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        token: bool,
    ) -> (u16, Value) {
        self.inner
            .call_as(method, path, body, token.then_some("token"), None)
            .await
    }

    /// A POST with the service token, and the person key when one is given: what an engine and the desktop shell send.
    async fn post(&self, path: &str, body: Value, token: bool, key: Option<&str>) -> (u16, Value) {
        self.inner
            .call_as("POST", path, Some(body), token.then_some("token"), key)
            .await
    }
}

#[tokio::test]
async fn a_person_saves_settings_and_reads_them_back() {
    let app = serve("flow", true, false).await;
    let project = fixtures::add_project(&app.core, app.dir.join("project").to_str().unwrap());
    let (status, state) = app
        .call(
            "GET",
            &format!("/api/crew/capacity?project={project}"),
            None,
            true,
        )
        .await;
    assert_eq!(
        (status, &state["pause_enabled"], &state["limit"]),
        (200, &json!(false), &json!(8))
    );
    let body =
        json!({ "project": project, "limit": 4, "sampling": "one_in_four", "pause_enabled": true });
    let (status, saved) = app.call("POST", SETTINGS, Some(body), true).await;
    assert_eq!(
        (status, &saved["limit"], &saved["pause_enabled"]),
        (200, &json!(4), &json!(true))
    );
    let (status, _) = app
        .call("POST", SETTINGS, Some(json!({ "project": project, "limit": 0, "sampling": "off", "pause_enabled": false })), true)
        .await;
    assert_eq!(status, 400);
    let (status, cover) = app
        .call(
            "GET",
            &format!("/api/crew/capacity/coverage?project={project}"),
            None,
            true,
        )
        .await;
    assert_eq!((status, &cover["merges"]), (200, &json!(0)));
    assert!(cover["began_unix"].is_null());
}

#[tokio::test]
async fn the_state_read_lists_the_held_starts_and_stays_a_read() {
    let app = serve("held", true, false).await;
    let project = fixtures::add_project(&app.core, app.dir.join("project").to_str().unwrap());
    let path = format!("/api/crew/capacity?project={project}");
    let (status, state) = app.call("GET", &path, None, true).await;
    assert_eq!((status, &state["held"]), (200, &json!([])));
    fixtures::held_start(
        &app.core,
        &project,
        "review_fix",
        "fp-1",
        (9, 8, 100),
        Some(150),
    );
    fixtures::held_start(
        &app.core,
        &project,
        "comment_fix",
        "h-2",
        (11, 8, 200),
        None,
    );
    let (status, state) = app.call("GET", &path, None, true).await;
    assert_eq!(status, 200);
    let held = state["held"].as_array().unwrap();
    assert_eq!(held.len(), 2);
    assert_eq!(
        (
            &held[0]["kind"],
            &held[0]["state"],
            &held[0]["started_unix"]
        ),
        (&json!("review_fix"), &json!("started"), &json!(150))
    );
    assert_eq!(
        (
            &held[1]["kind"],
            &held[1]["state"],
            &held[1]["waiting"],
            &held[1]["started_unix"]
        ),
        (
            &json!("comment_fix"),
            &json!("held"),
            &json!(11),
            &Value::Null
        )
    );
    assert!(
        held.iter()
            .all(|h| h.get("text").is_none() && h.get("prompt").is_none())
    );
}

#[tokio::test]
async fn the_area_coverage_read_returns_files_and_validates_query() {
    let app = serve("area-cover", true, false).await;
    let project = fixtures::add_project(&app.core, app.dir.join("project").to_str().unwrap());
    let (status, body) = app
        .call(
            "GET",
            &format!("/api/crew/capacity/coverage/area?project={project}&area=web/auth"),
            None,
            true,
        )
        .await;
    assert_eq!(
        (status, &body["area"], &body["files"]),
        (200, &json!("web/auth"), &json!([]))
    );
    let (bad_status, _) = app
        .call(
            "GET",
            &format!("/api/crew/capacity/coverage/area?project={project}&area=../secret"),
            None,
            true,
        )
        .await;
    assert_eq!(bad_status, 400);
}

/// The two capacity writes are `Person` routes: an engine holding only the service token is refused by the person layer,
/// with no key or a wrong one, and nothing it sent is stored; the person's own key does both. Autopilot's refusal of an
/// agent's request by path (N1) is `orbyn-core`'s and is asserted here first, so the two halves meet at this route.
#[tokio::test]
async fn the_capacity_writes_need_the_person_key_and_store_nothing_without_it() {
    for path in [SETTINGS, TASK] {
        assert!(changes_crew_state(path), "{path}");
    }
    assert!(!changes_crew_state("/api/crew/capacity"));
    assert!(!changes_crew_state("/api/crew/capacity/coverage"));
    assert!(!changes_crew_state("/api/crew/capacity/coverage/area"));

    // No development override: this launch's person key is the only way in, as in the build a person uses.
    let app = serve_with(
        "capacity-key",
        true,
        false,
        Access::new("token", vec![], None).with_person_key(Some("the-key")),
    )
    .await;
    let project = fixtures::add_project(&app.core, app.dir.join("project").to_str().unwrap());
    let (task, _) = seed_task(&app.core, "capacity");
    let task_path = format!("/api/crew/capacity/tasks/{task}");
    let settings_body =
        json!({ "project": project, "limit": 4, "sampling": "one_in_four", "pause_enabled": true });
    let task_body = json!({ "priority": "low", "crew_started": true });
    // The capacity group's `Priority` is not public to this crate, so its Debug form is the readable witness of the stored pair.
    let stored = || format!("{:?}", app.core.store.crew_task_capacity(&task).unwrap());
    assert_eq!(stored(), "(Medium, false)");

    for (path, body) in [
        (SETTINGS, settings_body.clone()),
        (task_path.as_str(), task_body.clone()),
    ] {
        let (status, _) = app.post(path, body.clone(), false, Some("the-key")).await;
        assert_eq!(status, 401, "{path}: the service token comes first");
        for key in [None, Some("wrong")] {
            let (status, reply) = app.post(path, body.clone(), true, key).await;
            assert_eq!(
                (status, &reply["code"]),
                (403, &json!("person_required")),
                "{path}"
            );
        }
    }
    // Every refused call left the stored values alone: no settings saved, and the task as it was.
    let (_, before) = app
        .call(
            "GET",
            &format!("/api/crew/capacity?project={project}"),
            None,
            true,
        )
        .await;
    assert_eq!(
        (
            &before["settings_saved"],
            &before["limit"],
            &before["pause_enabled"]
        ),
        (&json!(false), &json!(8), &json!(false))
    );
    assert_eq!(stored(), "(Medium, false)");

    // With the key, a person's own save and task write work and are stored.
    let (status, saved) = app
        .post(SETTINGS, settings_body, true, Some("the-key"))
        .await;
    assert_eq!(
        (
            status,
            &saved["settings_saved"],
            &saved["limit"],
            &saved["pause_enabled"]
        ),
        (200, &json!(true), &json!(4), &json!(true))
    );
    let (status, answer) = app.post(&task_path, task_body, true, Some("the-key")).await;
    assert_eq!(
        (status, &answer["priority"], &answer["crew_started"]),
        (200, &json!("low"), &json!(true))
    );
    assert_eq!(stored(), "(Low, true)");
}

#[tokio::test]
async fn window_capacity_snapshot_and_pause_resume_toggle_over_http() {
    let app = serve_with(
        "window-capacity",
        true,
        false,
        Access::new("token", vec![], None).with_person_key(Some("the-key")),
    )
    .await;
    let project = fixtures::add_project(&app.core, app.dir.join("project").to_str().unwrap());
    let snap_path = format!("/api/crew/projects/{project}/window-capacity");
    let pause_path = format!("/api/crew/projects/{project}/window-capacity/pause");

    assert!(!changes_crew_state(&snap_path));
    assert!(changes_crew_state(&pause_path));

    // Initial snapshot returns 200 and reports admission open.
    let (status, snap) = app.call("GET", &snap_path, None, true).await;
    assert_eq!(
        (status, &snap["paused"], &snap["pause_reason"]),
        (200, &json!(false), &Value::Null)
    );
    assert!(
        snap["effective_budget"]["max_concurrent_workers"]
            .as_u64()
            .unwrap()
            >= 1
    );
    assert_eq!(snap["reserved"]["active_workers"], json!(0));
    assert_eq!(snap["unknown_cost_runs"], json!(0));

    // Unknown project fails closed with 404.
    let (missing_status, _) = app
        .call(
            "GET",
            "/api/crew/projects/no-such-project/window-capacity",
            None,
            true,
        )
        .await;
    assert_eq!(missing_status, 404);

    // Pause write requires the person key; refusals leave admission open.
    for key in [None, Some("wrong")] {
        let (status, reply) = app
            .post(
                &pause_path,
                json!({ "paused": true, "reason": "drill" }),
                true,
                key,
            )
            .await;
        assert_eq!((status, &reply["code"]), (403, &json!("person_required")));
    }
    let (_, still_open) = app.call("GET", &snap_path, None, true).await;
    assert_eq!(still_open["paused"], json!(false));

    // Invalid multiline reason is rejected with 400.
    let (bad_status, _) = app
        .post(
            &pause_path,
            json!({ "paused": true, "reason": "line1\nline2" }),
            true,
            Some("the-key"),
        )
        .await;
    assert_eq!(bad_status, 400);

    // Person pauses admission with a reason, then resumes cleanly.
    let (status, paused_snap) = app
        .post(
            &pause_path,
            json!({ "paused": true, "reason": "operator drill" }),
            true,
            Some("the-key"),
        )
        .await;
    assert_eq!(
        (status, &paused_snap["paused"], &paused_snap["pause_reason"]),
        (200, &json!(true), &json!("operator drill"))
    );
    let (status, resumed_snap) = app
        .post(
            &pause_path,
            json!({ "paused": false }),
            true,
            Some("the-key"),
        )
        .await;
    assert_eq!(
        (
            status,
            &resumed_snap["paused"],
            &resumed_snap["pause_reason"]
        ),
        (200, &json!(false), &Value::Null)
    );

    // Remote viewer is refused on the pause write.
    let remote = serve("window-remote", true, true).await;
    let remote_project =
        fixtures::add_project(&remote.core, remote.dir.join("project").to_str().unwrap());
    let (remote_status, remote_body) = remote
        .call(
            "POST",
            &format!("/api/crew/projects/{remote_project}/window-capacity/pause"),
            Some(json!({ "paused": true })),
            true,
        )
        .await;
    assert_eq!(
        (remote_status, &remote_body["code"]),
        (403, &json!("local_only"))
    );
}

#[tokio::test]
async fn platform_qualification_returns_honest_pilot_matrix() {
    assert!(!changes_crew_state("/api/crew/platform-qualification"));
    let app = serve("platform-qual", true, false).await;
    let (status, body) = app
        .call("GET", "/api/crew/platform-qualification", None, true)
        .await;
    assert_eq!(status, 200);
    let entries = &body["entries"];
    assert_eq!(
        entries["macos"]["capabilities"]["browser_session"]["status"],
        json!("qualified")
    );
    assert_eq!(
        entries["macos"]["capabilities"]["guest_desktop_contract"]["status"],
        json!("qualified")
    );
    assert_eq!(
        entries["macos"]["capabilities"]["live_guest_desktop_hardware"]["status"],
        json!("contract_only")
    );
    assert_eq!(
        entries["linux"]["capabilities"]["live_guest_desktop_hardware"]["status"],
        json!("contract_only")
    );
    assert_eq!(
        entries["windows"]["capabilities"]["browser_session"]["status"],
        json!("unverified")
    );
    assert_eq!(
        entries["windows"]["capabilities"]["guest_desktop_contract"]["status"],
        json!("contract_only")
    );
    assert_eq!(
        entries["windows"]["capabilities"]["live_guest_desktop_hardware"]["status"],
        json!("blocked")
    );
}

#[tokio::test]
async fn window_capacity_and_platform_qualification_fail_closed_when_crew_preview_off() {
    let app = serve("window-preview-off", false, false).await;
    let project = fixtures::add_project(&app.core, app.dir.join("project").to_str().unwrap());
    let (snap_status, _) = app
        .call(
            "GET",
            &format!("/api/crew/projects/{project}/window-capacity"),
            None,
            true,
        )
        .await;
    let (pause_status, _) = app
        .call(
            "POST",
            &format!("/api/crew/projects/{project}/window-capacity/pause"),
            Some(json!({ "paused": true })),
            true,
        )
        .await;
    let (qual_status, _) = app
        .call("GET", "/api/crew/platform-qualification", None, true)
        .await;
    assert_eq!((snap_status, pause_status, qual_status), (404, 404, 404));
}
