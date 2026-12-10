//! A stop the service made itself (budget, repeated failure) on `GET /api/crew/needs-you`: a trip-wire item with its own sentence
//! and dismissible, over HTTP; a stop the lead asked for is not listed.

use serde_json::json;

use super::crew_tasks_tests::{seed_task, serve};

async fn stopped(name: &str, reason: &str) -> (super::crew_tasks_tests::Served, String) {
    let app = serve(name, true, false).await;
    let (task, _key) = seed_task(&app.core, name);
    app.core
        .store
        .add_crew_run(&task, "lead-1", "member-01")
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "routed", None)
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "running", None)
        .unwrap();
    app.core
        .store
        .move_crew_task(&task, "stopped", Some(reason))
        .unwrap();
    (app, task)
}

#[tokio::test]
async fn a_budget_stop_is_a_dismissible_tripwire_item_with_its_sentence() {
    let (app, task) = stopped("self-stop-budget", "budget").await;
    let (status, list) = app.get("/api/crew/needs-you").await;
    assert_eq!(status, 200);
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{list}");
    assert_eq!(items[0]["id"], task.as_str());
    assert_eq!(items[0]["kind"], "tripwire_stop");
    assert_eq!(items[0]["dismissible"], true);
    assert_eq!(
        items[0]["reason"],
        "The task used up its budget, so the worker stopped."
    );

    let url = format!("http://127.0.0.1:{}/api/crew/needs-you/dismiss", app.port);
    let response = reqwest::Client::new()
        .post(url)
        .bearer_auth("token")
        .json(&json!({ "kind": "tripwire_stop", "id": task }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let (_, after) = app.get("/api/crew/needs-you").await;
    assert_eq!(after["count"], 0, "{after}");
}

#[tokio::test]
async fn a_repeated_failure_stop_has_its_sentence_and_a_lead_stop_is_not_listed() {
    let (app, _task) = stopped("self-stop-failing", "repeated_failure").await;
    let (_, list) = app.get("/api/crew/needs-you").await;
    assert_eq!(
        list["items"][0]["reason"],
        "The same check kept failing, so the worker stopped."
    );

    let (asked, _task) = stopped("self-stop-asked", "lead_stopped").await;
    let (_, none) = asked.get("/api/crew/needs-you").await;
    assert_eq!(none["count"], 0, "{none}");
}
