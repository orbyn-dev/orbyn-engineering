//! `POST /api/crew/tasks/{id}/retry-elsewhere` over HTTP, and the dismiss of a task that could not start (the existing cancel): the
//! Preview gate, the remote refusal, the answers for a task that does not exist or did start, and a waiting task that cancels. The
//! engine side (another engine, the lead's message) is tested in the core on fake engines.

use std::ops::Deref;

use orbyn_contracts as wire;
use serde_json::{Value, json};

use super::crew_cancel_tests::audit_count;
use super::crew_tasks_tests::seed_task;
use super::fixture;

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
    let inner = fixture::serve_crew(&format!("orbynd-retry-{name}"), preview, remote);
    Served { inner }
}

impl Served {
    async fn cancel(&self, id: &str) -> (u16, Value) {
        self.post(id, "cancel").await
    }

    async fn retry(&self, id: &str) -> (u16, Value) {
        self.post(id, "retry-elsewhere").await
    }

    async fn reassign(&self, id: &str, body: Value) -> (u16, Value) {
        self.inner
            .post_json(&format!("/api/crew/tasks/{id}/reassign"), body)
            .await
    }

    async fn post(&self, id: &str, what: &str) -> (u16, Value) {
        self.inner
            .post(&format!("/api/crew/tasks/{id}/{what}"))
            .await
    }

    fn task(&self, label: &str) -> String {
        seed_task(&self.core, label).0
    }

    fn audit(&self, action: &str) -> usize {
        audit_count(&self.core, action)
    }
}

#[tokio::test]
async fn an_unknown_task_is_404_and_a_task_that_did_start_is_409() {
    let app = serve("states", true, false).await;
    let (status, body) = app.retry("no-such-task").await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    let id = app.task("a");
    let (status, body) = app.retry(&id).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));
    assert_eq!(
        app.core.store.crew_task(&id).unwrap().unwrap().state,
        "briefed"
    );
    assert_eq!(app.audit("crew.task.cancel"), 0);
}

#[tokio::test]
async fn a_waiting_task_is_dismissed_by_the_existing_cancel_with_its_audit_rows() {
    let app = serve("dismiss", true, false).await;
    let id = app.task("c");
    app.core
        .store
        .move_crew_task(&id, "needs_person", None)
        .unwrap();
    let (status, body) = app.cancel(&id).await;
    assert_eq!(
        (status, &body),
        (
            200,
            &json!({ "task": id, "state": "cancelled", "already": false })
        )
    );
    assert_eq!(app.audit("crew.task.cancel"), 1);
    assert_eq!(app.audit("crew.task.cancelled"), 1);
}

#[tokio::test]
async fn a_reassign_needs_the_engine_in_its_body_and_refuses_an_unknown_task_and_a_task_that_did_start()
 {
    let app = serve("reassign", true, false).await;
    let (status, body) = app
        .reassign("no-such-task", json!({ "engine": "beta" }))
        .await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    let id = app.task("r");
    let (status, body) = app.reassign(&id, json!({ "engine": "beta" })).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));
    let (status, _) = app.reassign(&id, json!({})).await;
    assert_eq!(status, 400, "the body names an engine");
    let (status, _) = app
        .reassign(&id, json!({ "engine": "beta", "extra": 1 }))
        .await;
    assert_eq!(status, 400, "no other field is read");
    assert_eq!(app.audit("crew.task.cancel"), 0);

    let off = serve("reassign-off", false, false).await;
    let (status, body) = off.reassign("task-1", json!({ "engine": "beta" })).await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));

    let running = app.task("running");
    app.core
        .store
        .add_crew_run(&running, "lead-running", "lead-01")
        .unwrap();
    app.core
        .store
        .move_crew_task(&running, "routed", None)
        .unwrap();
    app.core
        .store
        .move_crew_task(&running, "running", None)
        .unwrap();
    let (status, body) = app.reassign(&running, json!({ "engine": "beta" })).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));
    assert_eq!(
        app.core.store.crew_task(&running).unwrap().unwrap().state,
        "running"
    );
    assert_eq!(app.audit("crew.task.cancel"), 0);

    let done = app.task("done");
    app.core
        .store
        .move_crew_task(&done, "cancelled", None)
        .unwrap();
    let (status, body) = app.reassign(&done, json!({ "engine": "claude" })).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));

    let stopped = app.task("stopped");
    app.core
        .store
        .move_crew_task(&stopped, "needs_person", None)
        .unwrap();
    app.core
        .store
        .move_crew_task(&stopped, "stopped", Some("lead_stopped"))
        .unwrap();
    let (status, body) = app.reassign(&stopped, json!({ "engine": "claude" })).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));

    let passed = app.task("passed");
    let task = app.core.store.crew_task(&passed).unwrap().unwrap();
    app.core
        .store
        .add_crew_run(&passed, "lead-passed", "lead-01")
        .unwrap();
    app.core
        .store
        .move_crew_task(&passed, "needs_person", None)
        .unwrap();
    app.core
        .store
        .move_crew_task(&passed, "verifying", None)
        .unwrap();
    let mut value: Value = serde_json::from_str(include_str!(
        "../../../../../docs/crew/protocol/schemas/examples/evidence.valid.test-pass.json"
    ))
    .unwrap();
    value["crew_id"] = json!(task.crew_id);
    value["run_id"] = json!(task.run_id);
    let mut evidence: wire::CrewObject = serde_json::from_value(value).unwrap();
    let evidence_id = evidence.computed_id().unwrap();
    let wire::CrewObject::Evidence(ref mut inner) = evidence else {
        unreachable!();
    };
    inner.id = evidence_id.clone();
    app.core.store.add_crew_object(&passed, &evidence).unwrap();
    app.core
        .store
        .pass_crew_task(&passed, &[evidence_id.as_str().to_owned()])
        .unwrap();
    let (status, body) = app.reassign(&passed, json!({ "engine": "claude" })).await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));
}
