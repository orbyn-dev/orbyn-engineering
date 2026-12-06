//! `POST /api/crew/tasks/{id}/checks` over HTTP: Preview gate, bearer auth, `Person` key, `local_only`,
//! `folder_untrusted`, non-final task conflict, and persistence in `GET /api/crew/flow/tasks/{id}/run`
//! without touching `crew_evidence` or `crew_gates`.

use orbyn_core::crew::fixtures::git;
use orbyn_core::crew::rerun::fixtures::{task_for_lead, task_in};
use orbyn_core::store::{NewProject, NewThread};
use serde_json::{Value, json};

use super::crew_tasks_tests::{serve, serve_with};
use crate::http::access::Access;

async fn post_check(
    port: u16,
    task: &str,
    token: Option<&str>,
    person: Option<&str>,
    body: &Value,
) -> (u16, Value) {
    let url = format!("http://127.0.0.1:{port}/api/crew/tasks/{task}/checks");
    let mut req = reqwest::Client::new().post(url).json(body);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    if let Some(p) = person {
        req = req.header("x-orbyn-person", p);
    }
    let res = req.send().await.unwrap();
    let status = res.status().as_u16();
    let text = res.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

#[tokio::test]
async fn add_check_route_enforces_gates_auth_person_key_and_persists_without_evidence() {
    let sample_body = json!({
        "kind": "test",
        "proves": "Rejects external redirect targets",
        "does_not_prove": "Third-party SSO",
        "params": { "run": "cargo test redirect" }
    });

    // Preview off -> 404.
    let off = serve("addchk-off", false, false).await;
    let (status, _) = post_check(off.port, "sha256:abc", Some("token"), None, &sample_body).await;
    assert_eq!(status, 404);

    // Remote viewer -> 403 local_only.
    let remote = serve("addchk-remote", true, true).await;
    let (status, body) =
        post_check(remote.port, "sha256:abc", Some("token"), None, &sample_body).await;
    assert_eq!((status, body["code"].as_str()), (403, Some("local_only")));

    // Enforced Person key: missing key -> 403 desktop_required; missing token -> 401.
    let app = serve_with(
        "addchk-person",
        true,
        false,
        Access::new("token", vec![], None)
            .with_person_key(Some("person-secret"))
            .with_dev_person_override(false),
    )
    .await;
    let repo = app.core.config.data_dir.join("repo");
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "base"]);

    let task = task_in(&app.core, &repo, &["echo ok"], "running").await;

    let (status, _) = post_check(app.port, &task, None, None, &sample_body).await;
    assert_eq!(status, 401);

    let (status, body) = post_check(app.port, &task, Some("token"), None, &sample_body).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("desktop_required"))
    );

    // Active task (running) -> 409 task_busy.
    let (status, body) = post_check(
        app.port,
        &task,
        Some("token"),
        Some("person-secret"),
        &sample_body,
    )
    .await;
    assert_eq!((status, body["code"].as_str()), (409, Some("task_busy")));

    // Move task to cancelled (final), then save check -> 200 and visible on Run page.
    app.core
        .store
        .move_crew_task(&task, "cancelled", None)
        .unwrap();
    let (status, added) = post_check(
        app.port,
        &task,
        Some("token"),
        Some("person-secret"),
        &sample_body,
    )
    .await;
    assert_eq!(status, 200, "{added}");
    assert_eq!(added["kind"], "test");
    assert_eq!(added["label"], "cargo test redirect");
    assert_eq!(added["proves"], "Rejects external redirect targets");
    assert_eq!(added["does_not_prove"], "Third-party SSO");

    assert!(app.core.store.crew_evidence(&task).unwrap().is_empty());
    assert!(app.core.store.crew_gates(&task).unwrap().is_empty());

    let (status, run) = app.get(&format!("/api/crew/flow/tasks/{task}/run")).await;
    assert_eq!(status, 200);
    assert_eq!(run["added_checks"].as_array().unwrap().len(), 1);
    assert_eq!(run["added_checks"][0], added);

    // Untrusted project -> 403 folder_untrusted.
    let untrusted_repo = app.core.config.data_dir.join("untrusted-repo");
    git(&untrusted_repo, &["init", "-q"]);
    std::fs::write(untrusted_repo.join("a.txt"), "a\n").unwrap();
    git(&untrusted_repo, &["add", "."]);
    git(&untrusted_repo, &["commit", "-q", "-m", "base"]);
    let untrusted = app
        .core
        .store
        .add_project(NewProject {
            path: &untrusted_repo.to_string_lossy(),
            name: "untrusted",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    assert!(!untrusted.trusted);
    let untrusted_thread = app
        .core
        .store
        .create_thread(NewThread {
            project_id: untrusted.id,
            title: "Lead".into(),
            engine: "claude".into(),
            model: None,
            cwd: untrusted_repo.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let untrusted_task = task_for_lead(
        &app.core,
        &untrusted_thread.id,
        &untrusted_repo,
        &["echo ok"],
        "passed",
    )
    .await;
    let (status, body) = post_check(
        app.port,
        &untrusted_task,
        Some("token"),
        Some("person-secret"),
        &sample_body,
    )
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (403, Some("folder_untrusted"))
    );
}
