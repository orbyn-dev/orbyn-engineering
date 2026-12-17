//! Explicit deliverable routes over HTTP: Preview, bearer auth, `Person` key, `local_only`,
//! observed/write-scope refusal, workspace path safety, session delivery and idempotent removal.

use orbyn_core::crew::fixtures::git;
use orbyn_core::crew::rerun::fixtures::task_in;
use serde_json::{Value, json};

use super::crew_tasks_tests::{Served, serve_with};
use super::fixture;

const KEY: &str = "person-key";

async fn call(
    app: &Served,
    method: &str,
    path: &str,
    body: Option<Value>,
    person: Option<&str>,
) -> (u16, Value) {
    app.call_as(method, path, body, Some("token"), person).await
}

fn body(task: &str, path: &str) -> Value {
    json!({ "task_id": task, "path": path })
}

#[tokio::test]
async fn deliverable_routes_require_person_refuse_out_of_scope_and_persist_in_session() {
    let app = serve_with("deliverables", true, false, fixture::person_access(KEY)).await;
    let repo = app.core.config.data_dir.join("deliverables-repo");
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("README.md"), "base\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "base"]);
    let task = task_in(&app.core, &repo, &["echo ok"], "passed").await;
    let lead = app
        .core
        .store
        .crew_run(&task)
        .unwrap()
        .unwrap()
        .lead_thread_id;
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(repo.join("docs")).unwrap();
    std::fs::create_dir_all(repo.join("other")).unwrap();
    std::fs::write(repo.join("src/ok.ts"), "export const ok = true;\n").unwrap();
    std::fs::write(repo.join("docs/observed.md"), "# Observed\n").unwrap();
    std::fs::write(repo.join("other/outside.ts"), "export {};\n").unwrap();
    let base = format!("/api/crew/threads/{lead}/session/deliverables");
    let session = format!("/api/crew/threads/{lead}/session");

    // The read is local and carries no deliverables yet.
    let (status, view) = call(&app, "GET", &session, None, None).await;
    assert_eq!(status, 200);
    assert_eq!(view["deliverables"], json!([]));

    // Presenting is a Person/local-only write: no key or a wrong key is refused.
    let present = body(&task, "src/ok.ts");
    let (status, denied) = call(&app, "POST", &base, Some(present.clone()), None).await;
    assert_eq!(
        (status, denied["code"].as_str()),
        (403, Some("person_required"))
    );
    let (status, denied) = call(&app, "POST", &base, Some(present.clone()), Some("wrong")).await;
    assert_eq!(
        (status, denied["code"].as_str()),
        (403, Some("person_required"))
    );

    // A file inside the write scope is presentable; the passed task's recorded check makes it verified.
    let (status, row) = call(&app, "POST", &base, Some(present), Some(KEY)).await;
    assert_eq!(status, 200, "{row}");
    assert_eq!(row["path"], "src/ok.ts");
    assert_eq!(row["state"], "verified");
    assert_eq!(row["evidence"], "It runs.");
    assert_eq!(row["revision"], "1".repeat(40));
    assert_eq!(row["producing_bot_id"], "member-01");
    assert_eq!(row["selected_by"], "person");
    assert!(
        row["digest"]
            .as_str()
            .is_some_and(|digest| digest.len() == 64)
    );
    assert_eq!(row["size"], 24);

    // Out-of-scope, unobserved, absolute, traversal, glob, drive and `.git` paths fail closed.
    let absolute = repo.join("src/ok.ts").to_string_lossy().into_owned();
    for bad in [
        "other/outside.ts",
        "docs/observed.md",
        "src/../other/outside.ts",
        absolute.as_str(),
        "src/*.ts",
        "C:/temp/ok.ts",
        ".git/config",
        "src/ok.ts/",
    ] {
        let (status, refused) = call(&app, "POST", &base, Some(body(&task, bad)), Some(KEY)).await;
        assert_eq!(status, 400, "{bad}: {refused}");
        assert_eq!(refused["code"], "invalid_input", "{bad}");
    }
    // A missing file in the write scope is refused rather than stored with an invented digest.
    let (status, refused) = call(
        &app,
        "POST",
        &base,
        Some(body(&task, "src/missing.ts")),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 400, "{refused}");
    assert_eq!(refused["code"], "invalid_input");

    // The session read carries the presented row with the producing bot and revision.
    let (status, view) = call(&app, "GET", &session, None, None).await;
    assert_eq!(status, 200);
    let rows = view["deliverables"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{view}");
    assert_eq!(rows[0]["state"], "verified");
    assert_eq!(rows[0]["revision"], "1".repeat(40));

    // Removing is Person-only and idempotent.
    let remove = format!("{base}/remove");
    let (status, denied) = call(
        &app,
        "POST",
        &remove,
        Some(json!({ "path": "src/ok.ts" })),
        None,
    )
    .await;
    assert_eq!(
        (status, denied["code"].as_str()),
        (403, Some("person_required"))
    );
    let (status, _) = call(
        &app,
        "POST",
        &remove,
        Some(json!({ "path": "src/ok.ts" })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 200);
    let (status, _) = call(
        &app,
        "POST",
        &remove,
        Some(json!({ "path": "src/ok.ts" })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 200, "removal is idempotent");
    let (status, view) = call(&app, "GET", &session, None, None).await;
    assert_eq!(status, 200);
    let rows = view["deliverables"].as_array().unwrap();
    assert!(rows.is_empty(), "{view}");
}

#[tokio::test]
async fn deliverable_routes_are_local_only_and_preview_gated() {
    // Remote viewer: refused before the handler with local_only.
    let remote = serve_with(
        "deliverables-remote",
        true,
        true,
        fixture::person_access(KEY),
    )
    .await;
    let (status, body) = call(
        &remote,
        "POST",
        "/api/crew/threads/th-remote/session/deliverables",
        Some(json!({ "task_id": "task-1", "path": "src/ok.ts" })),
        Some(KEY),
    )
    .await;
    assert_eq!((status, body["code"].as_str()), (403, Some("local_only")));

    // Preview off: the route does not exist.
    let off = fixture::serve_crew_with(
        "orbynd-flow-deliverables-off",
        false,
        false,
        fixture::person_access(KEY),
    );
    let (status, _) = call(
        &off,
        "POST",
        "/api/crew/threads/th-off/session/deliverables",
        Some(json!({ "task_id": "task-1", "path": "src/ok.ts" })),
        Some(KEY),
    )
    .await;
    assert_eq!(status, 404);
}
