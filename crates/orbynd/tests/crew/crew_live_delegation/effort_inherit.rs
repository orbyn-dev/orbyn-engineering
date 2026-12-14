use serde_json::{Value, json};

use super::support::{Service, TempDir};
use super::{crew_options, init_git_project, put_json, ready_profile_json, wait_for_bot};

#[tokio::test]
async fn bot_effort_default_does_not_inherit_lead_effort_on_new_worker() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
    let project = service.project(&checkout, true).await;

    // Warm up both engine model caches so `selection::check` runs against authoritative catalogs.
    let claude_models = service.json("/api/engines/claude/models").await;
    let haiku = claude_models["models"]
        .as_array()
        .and_then(|list| list.iter().find(|m| m["id"] == "haiku"))
        .expect("claude catalog includes haiku");
    assert!(
        haiku["options"].as_array().is_some_and(Vec::is_empty),
        "haiku must have no effort option: {haiku}"
    );
    let codex_models = service.json("/api/engines/codex/models").await;
    assert!(
        codex_models["models"]
            .as_array()
            .is_some_and(|list| list.iter().any(|m| m["id"] == "fake-big")),
        "{codex_models}"
    );

    // 1. Same-engine `claude` lead with `effort: "max"` delegating to a brand-new `haiku` worker
    //    configured with `effort: "default"` must NOT inherit `"max"` (which has no effort option).
    let claude_lead = service.thread(&project, "claude").await;
    let (patch_status, patched_claude) = service
        .patch(&claude_lead, json!({ "effort": "max" }))
        .await;
    assert_eq!(patch_status, 200, "{patched_claude}");
    assert_eq!(patched_claude["effort"], "max", "{patched_claude}");

    let (status, saved_claude) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([{
                "id": "haiku_worker",
                "name": "HaikuWorker",
                "role": "researcher",
                "face_shape": "circle",
                "face_color": "#22C55E",
                "provider": "claude",
                "model": "haiku",
                "effort": "default",
                "worktree_isolated": false,
                "enabled": true
            }]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved_claude}");

    let (status, dispatch_claude) = service
        .send(
            &format!("/api/crew/threads/{claude_lead}/channel/post"),
            json!({
                "project_id": project,
                "text": "@HaikuWorker inspect without inheriting lead effort"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch_claude}");
    assert_eq!(dispatch_claude["state"], "dispatched", "{dispatch_claude}");

    let done_claude = wait_for_bot(&service, &claude_lead, "haiku_worker", |bot| {
        bot["state"] == "dormant" && bot["queue_depth"] == 0
    })
    .await;
    assert_eq!(done_claude["status_label"], "Done", "{done_claude}");
    assert!(done_claude["last_error"].is_null(), "{done_claude}");
    let claude_worker_id = done_claude["worker_thread_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("haiku_worker worker_thread_id populated")
        .to_owned();

    let claude_worker_info = service
        .json(&format!("/api/threads/{claude_worker_id}"))
        .await;
    assert!(
        claude_worker_info.get("effort").is_none_or(Value::is_null),
        "new claude worker thread persisted effort must be None: {claude_worker_info}"
    );
    let claude_worker_events = service.all_events(&claude_worker_id).await;
    let claude_selection = claude_worker_events
        .iter()
        .rfind(|event| event["event"]["name"] == "engine.selection")
        .expect("engine.selection logged on claude worker")["event"]["value"]
        .clone();
    assert_eq!(claude_selection["model"], "haiku", "{claude_selection}");
    assert!(
        claude_selection.get("effort").is_none_or(Value::is_null),
        "new claude worker with default effort must omit effort override: {claude_selection}"
    );

    // 2. Same-engine `codex` lead with `effort: "xhigh"` delegating to a brand-new `fake-big`
    //    worker configured with `effort: "default"` must receive catalog default `"medium"` and
    //    persist `child_thread.effort == None`.
    let codex_lead = service.thread(&project, "codex").await;
    let (patch_status, patched_codex) = service
        .patch(&codex_lead, json!({ "effort": "xhigh" }))
        .await;
    assert_eq!(patch_status, 200, "{patched_codex}");
    assert_eq!(patched_codex["effort"], "xhigh", "{patched_codex}");

    let (status, saved_codex) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([{
                "id": "codex_worker",
                "name": "CodexWorker",
                "role": "builder",
                "face_shape": "squircle",
                "face_color": "#4F8EF7",
                "provider": "codex",
                "model": "fake-big",
                "effort": "default",
                "worktree_isolated": false,
                "enabled": true
            }]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved_codex}");

    let (status, dispatch_codex) = service
        .send(
            &format!("/api/crew/threads/{codex_lead}/channel/post"),
            json!({
                "project_id": project,
                "text": "@CodexWorker build with catalog default effort"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch_codex}");
    assert_eq!(dispatch_codex["state"], "dispatched", "{dispatch_codex}");

    let done_codex = wait_for_bot(&service, &codex_lead, "codex_worker", |bot| {
        bot["state"] == "dormant" && bot["queue_depth"] == 0
    })
    .await;
    assert_eq!(done_codex["status_label"], "Done", "{done_codex}");
    assert!(done_codex["last_error"].is_null(), "{done_codex}");
    let codex_worker_id = done_codex["worker_thread_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("codex_worker worker_thread_id populated")
        .to_owned();

    let codex_worker_info = service
        .json(&format!("/api/threads/{codex_worker_id}"))
        .await;
    assert!(
        codex_worker_info.get("effort").is_none_or(Value::is_null),
        "new codex worker thread persisted effort must be None: {codex_worker_info}"
    );
    let codex_worker_events = service.all_events(&codex_worker_id).await;
    let codex_selection = codex_worker_events
        .iter()
        .rfind(|event| event["event"]["name"] == "engine.selection")
        .expect("engine.selection logged on codex worker")["event"]["value"]
        .clone();
    assert_eq!(codex_selection["model"], "fake-big", "{codex_selection}");
    assert_eq!(
        codex_selection["effort"], "medium",
        "new codex worker with default effort must receive catalog default medium: {codex_selection}"
    );

    service.stop().await;
}
