use serde_json::{Value, json};

#[cfg(unix)]
use super::assert_all_dead;
use super::support::{Options, TempDir, setup, text_of, types_of};
use super::{assert_no_reply, engine_started, pid_env, wait_running};

#[tokio::test]
async fn codex_turn_maps_to_events_and_ignores_subagents() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "say hi").await;
    let events = service.all_events(&thread).await;
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(text_of(&events), "hello from codex");
    let types = types_of(&events);
    assert_eq!(types[0], "RUN_STARTED");
    for wanted in [
        "REASONING_MESSAGE_START",
        "REASONING_MESSAGE_CONTENT",
        "REASONING_MESSAGE_END",
        "ACTIVITY_SNAPSHOT",
        "TEXT_MESSAGE_END",
    ] {
        assert!(types.iter().any(|t| t == wanted), "{wanted} in {types:?}");
    }
    assert_eq!(types.last().unwrap(), "RUN_FINISHED");
}

#[tokio::test]
async fn codex_run_ignores_a_completed_turn_that_is_not_its_own() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[stale-turn]").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    assert_eq!(text_of(&events), "hello from codex");
}

#[tokio::test]
async fn codex_words_of_an_earlier_turn_do_not_make_a_silent_prompt_a_reply() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[leftover-turn] [silent]").await;
    assert_no_reply(&service, &thread).await;
    // The earlier turn's words are still shown.
    assert!(text_of(&service.all_events(&thread).await).contains("the old turn spoke"));
}

#[tokio::test]
async fn a_codex_turn_waits_for_its_tools_to_start() {
    let dir = TempDir::new();
    let options = Options {
        env: vec![("ORBYN_FAKE_SLOW_TOOLS".into(), "1".into())],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "codex").await;
    service.admit(&thread, "say hi").await;
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "hello from codex"
    );
}

#[tokio::test]
async fn codex_runs_every_turn_in_default_collaboration() {
    let dir = TempDir::new();
    let file = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            file.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.patch(&thread, json!({ "model": "fake-big", "effort": "xhigh", "options": { "service_tier": "priority" } })).await;
    service.admit(&thread, "plan it").await;
    assert_eq!(service.finished(&thread).await, "completed");
    service.admit(&thread, "continue normally").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let entries: Vec<Value> = std::fs::read_to_string(file)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let turns: Vec<Value> = entries
        .iter()
        .filter(|entry| entry["mode"] == "codex-turn")
        .map(|entry| serde_json::from_str(entry["args"][0].as_str().unwrap()).unwrap())
        .collect();
    assert_eq!(turns.len(), 2);
    for (turn, mode) in turns.iter().zip(["default", "default"]) {
        assert_eq!(turn["collaborationMode"]["mode"], mode);
        assert_eq!(turn["collaborationMode"]["settings"]["model"], "fake-big");
        assert_eq!(
            turn["collaborationMode"]["settings"]["reasoning_effort"],
            "xhigh"
        );
        assert!(turn["collaborationMode"]["settings"]["developer_instructions"].is_null());
        assert_eq!(turn["approvalPolicy"], "on-request");
        assert_eq!(turn["serviceTier"], "priority");
    }
    // Plan mode is gone: both turns can write.
    assert_eq!(turns[0]["sandboxPolicy"]["type"], "workspaceWrite");
    assert_eq!(turns[1]["sandboxPolicy"]["type"], "workspaceWrite");
    assert_eq!(turns[0]["threadId"], turns[1]["threadId"]);
    let threads: Vec<Value> = entries
        .iter()
        .filter(|entry| entry["mode"] == "codex-thread")
        .map(|entry| serde_json::from_str(entry["args"][0].as_str().unwrap()).unwrap())
        .collect();
    assert!(threads[0]["threadId"].is_null());
    assert_eq!(threads[1]["threadId"], turns[0]["threadId"]);
    let first_context = threads[0]["developerInstructions"].as_str().unwrap();
    let ordinary_context = threads[1]["developerInstructions"].as_str().unwrap();
    assert!(ordinary_context.starts_with("<orbyn_context>\nCheckout:"));
    assert_eq!(first_context, ordinary_context);
}

#[tokio::test]
async fn codex_approval_round_trips_and_second_run_resumes() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;
    assert_eq!(approval["kind"], "command");
    assert_eq!(service.run_state(&thread).await, "awaiting_approval");
    let id = approval["id"].as_str().unwrap();
    let (status, decided) = service.decide(id, true).await;
    assert_eq!(status, 200, "{decided}");
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    assert_eq!(text_of(&events), "decision accept");
    let types = types_of(&events);
    assert!(types.iter().any(|t| t == "TOOL_CALL_START"));
    assert!(types.iter().any(|t| t == "TOOL_CALL_RESULT"));
    let diff = events
        .iter()
        .find(|event| event["event"]["activityType"] == "diff")
        .unwrap();
    assert_eq!(diff["event"]["content"]["files"][0]["path"], "x");
}

#[tokio::test]
async fn codex_denial_reaches_the_engine() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;
    service
        .decide(approval["id"].as_str().unwrap(), false)
        .await;
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "decision decline"
    );
}

#[tokio::test]
async fn codex_unknown_server_request_is_refused() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[unknown-request]").await;
    service.finished(&thread).await;
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "refused -32601"
    );
}

#[tokio::test]
async fn codex_token_refresh_request_is_refused_over_the_wire() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[token-refresh]").await;
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "token refresh error -32601 result null"
    );
}

#[tokio::test]
async fn codex_cancel_interrupts_and_cleans_up() {
    let dir = TempDir::new();
    let (pids, options) = pid_env(&dir);
    let (service, thread) = setup(&dir, options, "codex").await;
    let run = service.admit(&thread, "[hang]").await;
    engine_started(&pids).await;
    wait_running(&service, &thread).await;
    let (status, _) = service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    assert_eq!(status, 202);
    assert_eq!(service.finished(&thread).await, "cancelled");
    #[cfg(unix)]
    assert_all_dead(&pids).await;
    drop(pids);
}

#[tokio::test]
async fn a_forced_stop_kills_the_engine_and_is_safe_to_repeat() {
    let dir = TempDir::new();
    let (pids, options) = pid_env(&dir);
    let (service, thread) = setup(&dir, options, "codex").await;
    let run = service.admit(&thread, "[hang]").await;
    engine_started(&pids).await;
    let path = format!("/api/threads/{thread}/force-stop");
    let (status, stopped) = service.send(&path, json!({})).await;
    assert_eq!(status, 200, "{stopped}");
    assert_eq!(stopped["run_id"], run);
    assert_eq!(stopped["state"], "cancelled");
    #[cfg(unix)]
    assert_all_dead(&pids).await;
    assert_eq!(service.finished(&thread).await, "cancelled");
    let (_, again) = service.send(&path, json!({})).await;
    assert_eq!(again["run_id"], Value::Null);
    let (status, _) = service
        .send("/api/threads/nothing/force-stop", json!({}))
        .await;
    assert_eq!(status, 404);
    let actions = service.audit(&thread).await;
    assert!(actions.iter().any(|row| row["action"] == "run.force_stop"));
}

#[tokio::test]
async fn codex_exit_during_approval_fails_and_expires() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[crash-in-approval]").await;
    let approval = service.pending().await;
    assert_eq!(service.finished(&thread).await, "failed");
    let (status, body) = service.decide(approval["id"].as_str().unwrap(), true).await;
    assert_eq!(status, 409);
    assert_eq!(body["code"], "already_decided");
    assert_eq!(body["detail"]["state"], "expired");
}

#[tokio::test]
async fn codex_failed_turn_reports_its_error_and_late_frames_are_dropped() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[fail][late]").await;
    assert_eq!(service.finished(&thread).await, "failed");
    let events = service.all_events(&thread).await;
    let last = events.last().unwrap();
    assert_eq!(last["event"]["type"], "RUN_ERROR");
    assert_eq!(last["event"]["message"], "fake failure");
    assert!(!text_of(&events).contains("too late"));
}

#[tokio::test]
async fn a_codex_usage_limit_stop_keeps_the_latest_spent_window_and_its_sentence() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[usage-limited]").await;
    assert_eq!(service.finished(&thread).await, "failed");
    let body = service.json(&format!("/api/threads/{thread}")).await;
    assert_eq!(body["last_run_state"], "failed", "{body}");
    // The limit is recorded on the thread with the later of the two spent windows, and
    // with the engine's own sentence: a generic failure records no limit at all.
    let limit = &body["lifecycle"]["limit"];
    assert_eq!(limit["resets_at"], "2027-01-15T09:00:00Z", "{body}");
    assert!(
        limit["message"]
            .as_str()
            .is_some_and(|message| message.contains("usage limit")),
        "the engine's own sentence is kept: {body}"
    );
}

#[tokio::test]
async fn a_codex_usage_limit_stop_leaves_the_spent_window_for_the_limits_read() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            launches.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "codex").await;
    service.admit(&thread, "[usage-limited]").await;
    assert_eq!(service.finished(&thread).await, "failed");
    // A later app-server session reports the spent windows, so the limits route shows
    // what stopped the run instead of the account's earlier 12%/40% report.
    let limits = service.json("/api/engines/codex/limits").await;
    assert_eq!(limits["windows"][0]["used_percent"], 100.0, "{limits}");
    assert_eq!(limits["windows"][1]["used_percent"], 100.0, "{limits}");
    assert_eq!(
        limits["windows"][0]["resets_at"], "2027-01-15T08:00:00Z",
        "{limits}"
    );
    assert_eq!(
        limits["windows"][1]["resets_at"], "2027-01-15T09:00:00Z",
        "{limits}"
    );
}

#[tokio::test]
async fn a_codex_auto_compaction_item_becomes_one_context_compacted_event() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    service.admit(&thread, "[auto-compact]").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    let compacted: Vec<&Value> = events
        .iter()
        .filter(|event| {
            event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "context.compacted"
        })
        .collect();
    assert_eq!(compacted.len(), 1, "{events:?}");
    assert_eq!(compacted[0]["event"]["value"]["trigger"], "auto");
    assert_eq!(
        compacted[0]["event"]["value"]["summary"],
        "fake auto-compaction summary"
    );

    // An ordinary turn records no compaction event of its own (the earlier
    // turn's event stays in the thread log).
    let ordinary_run = service.admit(&thread, "say hi").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    let compacted: Vec<&Value> = events
        .iter()
        .filter(|event| {
            event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "context.compacted"
        })
        .collect();
    assert_eq!(compacted.len(), 1, "{events:?}");
    assert_ne!(
        compacted[0]["run_id"].as_str(),
        Some(ordinary_run.as_str()),
        "an ordinary turn must not record a compaction event: {events:?}"
    );
}
