use std::cell::Cell;

use serde_json::{Value, json};

use super::support::{Service, TempDir};
use super::{
    bot_json, codex_turn_prompts, crew_options, init_git_project, put_json, ready_profile_json,
    wait_for_bot,
};

#[tokio::test]
async fn plain_messages_in_team_mode_stay_cos_direct_without_spawning_builder() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([bot_json("builder", "Builder", "builder", "codex", false)]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");

    let turns_before = codex_turn_prompts(&service).len();

    for text in ["Proceed", "retry this", "continue"] {
        let (status, decision) = service
            .send(
                &format!("/api/crew/threads/{thread}/channel/post"),
                json!({
                    "project_id": project,
                    "text": text,
                }),
            )
            .await;
        assert_eq!(status, 200, "{text}: {decision}");
        assert_eq!(decision["state"], "cos_direct", "{text}: {decision}");
        assert_eq!(
            decision["target"]["kind"], "cos_direct",
            "{text}: {decision}"
        );
        assert_eq!(decision["delegated_bots"], json!([]), "{text}: {decision}");
    }

    let bots_resp = service
        .json(&format!("/api/crew/threads/{thread}/bots"))
        .await;
    assert_eq!(bots_resp["state"], "cos_direct", "{bots_resp}");
    assert_eq!(bots_resp["bots"], json!([]), "{bots_resp}");
    assert_eq!(
        codex_turn_prompts(&service).len(),
        turns_before,
        "plain messages must spawn zero worker turns"
    );

    // Explicit @Builder mention still dispatches and runs a worker normally.
    let (status, mention) = service
        .send(
            &format!("/api/crew/threads/{thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "@Builder run after plain messages",
            }),
        )
        .await;
    assert_eq!(status, 200, "{mention}");
    assert_eq!(mention["state"], "dispatched", "{mention}");
    wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    assert!(
        codex_turn_prompts(&service).len() > turns_before,
        "explicit @Builder dispatch should execute a worker turn"
    );

    service.stop().await;
}

#[tokio::test]
async fn bot_effort_default_omits_override_and_extra_high_passes_xhigh() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
    let project = service.project(&checkout, true).await;
    let thread = service.thread(&project, "codex").await;

    // Populate codex and claude model caches; confirm claude's `haiku` has no effort option.
    let codex_models = service.json("/api/engines/codex/models").await;
    assert!(
        codex_models["models"]
            .as_array()
            .is_some_and(|list| list.iter().any(|m| m["id"] == "fake-big")),
        "{codex_models}"
    );
    let claude_models = service.json("/api/engines/claude/models").await;
    let haiku = claude_models["models"]
        .as_array()
        .and_then(|list| list.iter().find(|m| m["id"] == "haiku"))
        .expect("claude catalog includes haiku");
    assert!(
        haiku["options"].as_array().is_some_and(Vec::is_empty),
        "haiku must have no effort option: {haiku}"
    );

    // 1. Saving + dispatching effort: "xhigh" on Codex fake-big passes "xhigh".
    let (status, saved) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([{
                "id": "builder",
                "name": "Builder",
                "role": "builder",
                "face_shape": "squircle",
                "face_color": "#4F8EF7",
                "provider": "codex",
                "model": "fake-big",
                "effort": "xhigh",
                "worktree_isolated": false,
                "enabled": true
            }]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["roster"][0]["effort"], "xhigh", "{saved}");

    let post_path = format!("/api/crew/threads/{thread}/channel/post");
    let (status, dispatch1) = service
        .send(
            &post_path,
            json!({
                "project_id": project,
                "text": "@Builder run with xhigh effort"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch1}");
    assert_eq!(dispatch1["state"], "dispatched", "{dispatch1}");

    let done1 = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    assert!(done1["last_error"].is_null(), "{done1}");
    let worker_thread_id = done1["worker_thread_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("worker_thread_id populated")
        .to_owned();

    let worker_events_1 = service.all_events(&worker_thread_id).await;
    let selection1 = worker_events_1
        .iter()
        .rfind(|event| event["event"]["name"] == "engine.selection")
        .expect("engine.selection logged on worker thread")["event"]["value"]
        .clone();
    assert_eq!(selection1["model"], "fake-big", "{selection1}");
    assert_eq!(selection1["effort"], "xhigh", "{selection1}");

    let worker_thread_info_1 = service
        .json(&format!("/api/threads/{worker_thread_id}"))
        .await;
    assert_eq!(
        worker_thread_info_1["effort"], "xhigh",
        "{worker_thread_info_1}"
    );

    // 2. Switching the same bot to effort: "default" reuses the worker thread and clears "xhigh".
    let (status, saved_default) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([{
                "id": "builder",
                "name": "Builder",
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
    assert_eq!(status, 200, "{saved_default}");
    assert_eq!(
        saved_default["roster"][0]["effort"], "default",
        "{saved_default}"
    );

    let (status, dispatch2) = service
        .send(
            &post_path,
            json!({
                "project_id": project,
                "text": "@Builder run with default effort on reused worker"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch2}");
    assert_eq!(dispatch2["state"], "dispatched", "{dispatch2}");

    let done_count = Cell::new(0usize);
    service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM"
                && event["event"]["name"] == "crew.bot_result"
                && event["event"]["value"]["status"] == "Done"
            {
                done_count.set(done_count.get() + 1);
            }
            done_count.get() >= 2
        })
        .await;
    let done2 = wait_for_bot(&service, &thread, "builder", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    assert!(done2["last_error"].is_null(), "{done2}");
    assert_eq!(
        done2["worker_thread_id"].as_str(),
        Some(worker_thread_id.as_str()),
        "expected same worker thread to be reused: {done2}"
    );

    let worker_thread_info_2 = service
        .json(&format!("/api/threads/{worker_thread_id}"))
        .await;
    assert!(
        worker_thread_info_2
            .get("effort")
            .is_none_or(Value::is_null),
        "reused worker thread persisted effort must be cleared: {worker_thread_info_2}"
    );

    let finished_runs = Cell::new(0usize);
    let worker_events_2 = service
        .events_until(&worker_thread_id, None, |event| {
            if matches!(
                event["event"]["type"].as_str(),
                Some("RUN_FINISHED" | "RUN_ERROR")
            ) {
                finished_runs.set(finished_runs.get() + 1);
            }
            finished_runs.get() >= 2
        })
        .await;
    let selections: Vec<Value> = worker_events_2
        .iter()
        .filter(|event| event["event"]["name"] == "engine.selection")
        .map(|event| event["event"]["value"].clone())
        .collect();
    assert_eq!(selections.len(), 2, "{selections:?}");
    let selection2 = selections.last().unwrap();
    assert_eq!(selection2["model"], "fake-big", "{selection2}");
    // Codex keeps turn overrides, so clearing persisted "xhigh" sends the model default ("medium").
    assert_eq!(
        selection2["effort"], "medium",
        "switching back to default must clear prior xhigh override: {selection2}"
    );

    // 3. On a stateless-override engine (claude/fable), switching from "low" to "default" on a
    //    reused worker thread omits `effort` from `engine.selection` completely.
    // Use a researcher so the earlier builder batch does not request a review verdict.
    let (status, saved_fable_low) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([{
                "id": "fable_bot",
                "name": "FableBot",
                "role": "researcher",
                "face_shape": "hex",
                "face_color": "#4F8EF7",
                "provider": "claude",
                "model": "fable",
                "effort": "low",
                "worktree_isolated": false,
                "enabled": true
            }]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved_fable_low}");
    let (status, dispatch_fable_1) = service
        .send(
            &post_path,
            json!({
                "project_id": project,
                "text": "@FableBot run with low effort"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch_fable_1}");
    let done_fable_1 = wait_for_bot(&service, &thread, "fable_bot", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    assert!(done_fable_1["last_error"].is_null(), "{done_fable_1}");
    let fable_worker_id = done_fable_1["worker_thread_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("fable_bot worker_thread_id populated")
        .to_owned();

    let (status, saved_fable_default) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([{
                "id": "fable_bot",
                "name": "FableBot",
                "role": "researcher",
                "face_shape": "hex",
                "face_color": "#4F8EF7",
                "provider": "claude",
                "model": "fable",
                "effort": "default",
                "worktree_isolated": false,
                "enabled": true
            }]),
        ),
    )
    .await;
    assert_eq!(status, 200, "{saved_fable_default}");
    let (status, dispatch_fable_2) = service
        .send(
            &post_path,
            json!({
                "project_id": project,
                "text": "@FableBot run with default effort on reused worker"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch_fable_2}");
    let done_count = Cell::new(0usize);
    service
        .events_until(&thread, None, |event| {
            if event["event"]["type"] == "CUSTOM"
                && event["event"]["name"] == "crew.bot_result"
                && event["event"]["value"]["status"] == "Done"
            {
                done_count.set(done_count.get() + 1);
            }
            done_count.get() >= 4
        })
        .await;
    let done_fable_2 = wait_for_bot(&service, &thread, "fable_bot", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    assert!(done_fable_2["last_error"].is_null(), "{done_fable_2}");
    assert_eq!(
        done_fable_2["worker_thread_id"].as_str(),
        Some(fable_worker_id.as_str()),
        "{done_fable_2}"
    );
    let fable_runs = Cell::new(0usize);
    let fable_events = service
        .events_until(&fable_worker_id, None, |event| {
            if matches!(
                event["event"]["type"].as_str(),
                Some("RUN_FINISHED" | "RUN_ERROR")
            ) {
                fable_runs.set(fable_runs.get() + 1);
            }
            fable_runs.get() >= 2
        })
        .await;
    let fable_selections: Vec<Value> = fable_events
        .iter()
        .filter(|event| event["event"]["name"] == "engine.selection")
        .map(|event| event["event"]["value"].clone())
        .collect();
    assert_eq!(fable_selections.len(), 2, "{fable_selections:?}");
    assert_eq!(fable_selections[0]["effort"], "low", "{fable_selections:?}");
    assert!(
        fable_selections[1].get("effort").is_none_or(Value::is_null),
        "default effort must omit effort override on reused claude worker: {:?}",
        fable_selections[1]
    );

    // 4. Saving + dispatching effort: "default" on a model with NO effort option succeeds cleanly.
    let (status, saved_haiku) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        ready_profile_json(
            &project,
            "team",
            4,
            json!([{
                "id": "haiku_bot",
                "name": "HaikuBot",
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
    assert_eq!(status, 200, "{saved_haiku}");
    assert_eq!(
        saved_haiku["roster"][0]["effort"], "default",
        "{saved_haiku}"
    );

    let (status, dispatch3) = service
        .send(
            &post_path,
            json!({
                "project_id": project,
                "text": "@HaikuBot run without effort option"
            }),
        )
        .await;
    assert_eq!(status, 200, "{dispatch3}");
    assert_eq!(dispatch3["state"], "dispatched", "{dispatch3}");

    let done_haiku = wait_for_bot(&service, &thread, "haiku_bot", |bot| {
        bot["state"] == "dormant" && bot["status_label"] == "Done" && bot["queue_depth"] == 0
    })
    .await;
    assert!(done_haiku["last_error"].is_null(), "{done_haiku}");
    let haiku_worker_id = done_haiku["worker_thread_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("haiku_bot worker_thread_id populated")
        .to_owned();

    let haiku_events = service.all_events(&haiku_worker_id).await;
    let haiku_selection = haiku_events
        .iter()
        .rfind(|event| event["event"]["name"] == "engine.selection")
        .expect("engine.selection logged on haiku worker thread")["event"]["value"]
        .clone();
    assert_eq!(haiku_selection["model"], "haiku", "{haiku_selection}");
    assert!(
        haiku_selection.get("effort").is_none_or(Value::is_null),
        "default effort must omit effort override on model without effort option: {haiku_selection}"
    );

    service.stop().await;
}
