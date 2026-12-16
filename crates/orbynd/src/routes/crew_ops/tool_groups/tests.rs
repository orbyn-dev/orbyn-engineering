//! `GET /api/crew/threads/{id}/tool-groups`: trusted Code Mode parent groups over HTTP.

use orbyn_contracts::{AgUiEvent, ThreadToolGroups};
use orbyn_core::crew::fixtures::{self, ThreadSeed};
use orbyn_core::store::code_runs::{CodeRunEnd, NewCodeRun};
use serde_json::{Value, json};

use super::crew_tasks_tests::{Served, serve_with};
use super::fixture;

const KEY: &str = "person-key";

async fn call(app: &Served, path: &str) -> (u16, Value) {
    app.call_as("GET", path, None, Some("token"), None).await
}

fn parent_reply(store: &orbyn_core::Core, thread_id: &str, tool_call_id: &str, run_id: &str) {
    store
        .store
        .append_thread_event(
            thread_id,
            &AgUiEvent::ToolCallStart {
                tool_call_id: tool_call_id.into(),
                tool_call_name: "mcp__orbyn_engineering__orbyn_code_run".into(),
            },
        )
        .unwrap();
    store
        .store
        .append_thread_event(
            thread_id,
            &AgUiEvent::ToolCallArgs {
                tool_call_id: tool_call_id.into(),
                delta: json!({ "code": "return 1" }).to_string(),
            },
        )
        .unwrap();
    store
        .store
        .append_thread_event(
            thread_id,
            &AgUiEvent::ToolCallResult {
                message_id: format!("msg-{tool_call_id}"),
                tool_call_id: tool_call_id.into(),
                content: json!({ "status": "completed", "runId": run_id, "result": 1, "logs": [] })
                    .to_string(),
                role: None,
            },
        )
        .unwrap();
}

fn record_run(app: &Served, thread_id: &str, run_id: &str) {
    let store = &app.core.store;
    store
        .code_run_begin(&NewCodeRun {
            run_id: run_id.into(),
            thread_id: thread_id.into(),
            script: "return 1".into(),
            script_sha256: "sha".into(),
            seed_start_ms: 0,
            seed: 1,
            started_at: "2026-12-17T00:00:00Z".into(),
            crew_worker: true,
        })
        .unwrap();
    for (index, tool, status) in [
        (1, "orbyn_thread_list", "ok"),
        (2, "orbyn_thread_read", "failed"),
    ] {
        store
            .code_call_begin(run_id, index, tool, "digest", false)
            .unwrap();
        store
            .code_call_end(run_id, index, status, "result", 7)
            .unwrap();
    }
    store
        .code_run_end(
            run_id,
            &CodeRunEnd {
                status: "completed",
                ended_at: "2026-12-17T00:00:01Z".into(),
                error: None,
                result: Some("1".into()),
                logs: Vec::new(),
                logs_total: 0,
                truncated: false,
            },
        )
        .unwrap();
}

fn make_thread(app: &Served, title: &str) -> String {
    let repo = app.dir().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let project = fixtures::project(&app.core, &repo.to_string_lossy(), "tool groups", false);
    app.core.store.trust_project(&project.id, "test").unwrap();
    let cwd = repo.to_string_lossy().into_owned();
    fixtures::thread(
        &app.core,
        ThreadSeed::new(&project.id, title, "codex", &cwd),
    )
    .id
}

#[tokio::test]
async fn a_recorded_code_run_is_returned_under_its_trusted_parent() {
    let app = serve_with("tool-groups", true, false, fixture::person_access(KEY)).await;
    let team = make_thread(&app, "Team");
    record_run(&app, &team, "run_route");
    parent_reply(&app.core, &team, "tc-parent", "run_route");

    let (status, body) = call(&app, &format!("/api/crew/threads/{team}/tool-groups")).await;
    assert_eq!(status, 200, "{body}");
    let read: ThreadToolGroups = serde_json::from_value(body.clone()).unwrap();
    assert_eq!(read.thread_id, team);
    assert_eq!(read.groups.len(), 1);
    let group = &read.groups[0];
    assert_eq!(group.parent_tool_call_id, "tc-parent");
    assert_eq!(
        group.parent_tool_name,
        "mcp__orbyn_engineering__orbyn_code_run"
    );
    assert_eq!(group.parent_description, "Code Mode run");
    assert_eq!(group.run_id, "run_route");
    assert!(group.trusted);
    assert_eq!(group.child_count, 2);
    assert_eq!(group.children.len(), 2);
    assert_eq!(group.children[0].tool_call_id, "code-run:run_route:1");
    assert_eq!(group.children[0].index, 1);
    assert_eq!(group.children[0].tool, "orbyn_thread_list");
    assert_eq!(group.children[0].status, "ok");
    assert_eq!(group.children[0].duration_ms, Some(7));
    assert_eq!(group.children[1].status, "failed");

    // Another thread has no groups and never sees this thread's parent or children.
    let other = make_thread(&app, "Other");
    let (status, body) = call(&app, &format!("/api/crew/threads/{other}/tool-groups")).await;
    assert_eq!(status, 200, "{body}");
    let read: ThreadToolGroups = serde_json::from_value(body).unwrap();
    assert_eq!(read.thread_id, other);
    assert!(read.groups.is_empty());
}

#[tokio::test]
async fn the_read_is_local_behind_the_preview_gate_and_404s_an_unknown_thread() {
    // A remote viewer may read this Local view, and no person key is needed.
    let remote = serve_with(
        "tool-groups-remote",
        true,
        true,
        fixture::person_access(KEY),
    )
    .await;
    let (status, body) = call(&remote, "/api/crew/threads/missing/tool-groups").await;
    assert_eq!((status, body["code"].as_str()), (404, Some("not_found")));

    let off = serve_with("tool-groups-off", false, false, fixture::person_access(KEY)).await;
    let (status, _) = call(&off, "/api/crew/threads/any/tool-groups").await;
    assert_eq!(
        status, 404,
        "the route does not exist with Crew Preview off"
    );
}
