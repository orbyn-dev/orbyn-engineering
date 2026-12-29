//! `POST /api/crew/tasks/{id}/prove-head` over HTTP: the Preview gate, the credential, the remote refusal and the answers that come
//! before the forge is asked (an unknown task, a task with no pull request). What the proof itself does, with a real pull request
//! head and real checks, is `orbyn-core`'s `crew::tests::prove_head`.

use orbyn_core::crew::rerun::fixtures::task_in;
use serde_json::Value;

use super::crew_check_fixture::{Served, serve};

async fn prove(app: &Served, id: &str) -> (u16, Value) {
    app.post(&format!("/api/crew/tasks/{id}/prove-head")).await
}

#[tokio::test]
async fn runpage_stale_an_unknown_task_and_a_task_with_no_pull_request_are_refused_before_anything_is_written()
 {
    let app = serve("prove-input", true, false).await;
    let (status, body) = prove(&app, "no-such-task").await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));
    let repo = app.checkout("repo");
    let id = task_in(&app.core, &repo, &["touch ran"], "passed").await;
    let (status, body) = prove(&app, &id).await;
    assert_eq!((status, body["code"].as_str()), (422, Some("unsupported")));
    assert!(!repo.join("ran").exists(), "a command ran");
    assert!(
        app.audit("crew.task").is_empty(),
        "a refused request wrote a row"
    );
}
