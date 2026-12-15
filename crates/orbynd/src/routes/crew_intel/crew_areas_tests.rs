//! A person's two writes about one area over HTTP: the Preview gate, the local-only rule, the credential, the shape of a request and
//! the answers (`stale` is 409). The rules themselves, the trail and the audit row are tested in `orbyn-core`
//! (`crew/tests/autopilot_enforce.rs`, `store/crew_autonomy_tests.rs`).

use orbyn_core::crew::fixtures;
use serde_json::{Value, json};

use super::fixture;

const OVERRIDE: &str = "/api/crew/autopilot/areas/override";
const FOLLOW: &str = "/api/crew/autopilot/areas/follow";

fn choice(project: &str, choice: &str, acknowledged: bool, tripped_at: i64) -> Value {
    json!({
        "project": project,
        "area": "src/a",
        "choice": choice,
        "acknowledged": acknowledged,
        "seen": { "merges": 0, "reverts": 0, "tripped_at": tripped_at },
    })
}

#[tokio::test]
async fn a_choice_is_checked_then_recorded_once_and_followed_back() {
    let app = fixture::serve_crew("orbynd-areas-flow", true, false);
    let project = fixtures::add_project(&app.core, app.dir.join("project").to_str().unwrap());
    fixtures::lower_area(&app.core, &project, "src/a", 1_000);

    // Shape: unknown project, no acknowledgement, a choice above the ceiling, a record that is not the current one.
    let (status, _) = app
        .post_json(OVERRIDE, choice("no-such-project", "off", true, 1_000))
        .await;
    assert_eq!(status, 404);
    let (status, body) = app
        .post_json(OVERRIDE, choice(&project, "keep_ceiling", false, 1_000))
        .await;
    assert_eq!((status, &body["code"]), (400, &json!("invalid_input")));
    let (status, body) = app
        .post_json(OVERRIDE, choice(&project, "full", true, 1_000))
        .await;
    assert_eq!((status, &body["code"]), (400, &json!("invalid_input")));
    let (status, body) = app
        .post_json(OVERRIDE, choice(&project, "keep_ceiling", true, 5))
        .await;
    assert_eq!((status, &body["code"]), (409, &json!("stale")));
    let (status, _) = app.post_json(OVERRIDE, json!({ "project": project })).await;
    assert!(status == 400 || status == 422, "{status}");

    // The choice: the area as it now stands comes back, and the same choice again records nothing more.
    let (status, row) = app
        .post_json(OVERRIDE, choice(&project, "keep_ceiling", true, 1_000))
        .await;
    assert_eq!(status, 200, "{row}");
    assert_eq!(row["state"], "overridden");
    assert_eq!(row["override"]["choice"], "keep_ceiling");
    assert_eq!(row["now"], "full");
    let (status, _) = app
        .post_json(OVERRIDE, choice(&project, "keep_ceiling", true, 1_000))
        .await;
    assert_eq!(status, 200);
    let history = format!("/api/crew/autopilot/areas/history?project={project}&area=src%2Fa");
    let (_, trail) = app.get(&history).await;
    let kinds: Vec<&Value> = trail["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| &e["kind"])
        .collect();
    assert_eq!(kinds, [&json!("override_set"), &json!("demoted")]);
    assert_eq!(trail["events"][0]["decided_by"], "person");

    // Follow: the override ends, the breaker's lowering stands, and doing it twice records nothing more.
    let body = json!({ "project": project, "area": "src/a" });
    let (status, row) = app.post_json(FOLLOW, body.clone()).await;
    assert_eq!(status, 200, "{row}");
    assert!(row["override"].is_null());
    assert_eq!(row["now"], "on");
    let (status, _) = app.post_json(FOLLOW, body).await;
    assert_eq!(status, 200);
    let (_, trail) = app.get(&history).await;
    assert_eq!(trail["events"].as_array().unwrap().len(), 3);
    let stale =
        json!({ "project": project, "area": "src/a", "seen": { "merges": 9, "reverts": 9 } });
    let (status, body) = app.post_json(FOLLOW, stale).await;
    assert_eq!((status, &body["code"]), (409, &json!("stale")));
}
