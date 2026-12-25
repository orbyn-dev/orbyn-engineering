//! HTTP route tests for Crew settings, per-project profiles, SetupProber, thread channel routing,
//! delegated bot summaries, and `local_only` / `Person` key enforcement.

use std::ops::Deref;

use orbyn_core::crew::fixtures;
use serde_json::{Value, json};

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

async fn serve(remote: bool) -> Served {
    let inner = fixture::serve_crew_with(
        "orbynd-crew-channel",
        true,
        remote,
        fixture::person_access("person-key"),
    );
    Served { inner }
}

impl Served {
    async fn call(&self, method: &str, path: &str, body: Option<Value>, key: bool) -> (u16, Value) {
        self.inner
            .call_as(
                method,
                path,
                body,
                Some("token"),
                key.then_some("person-key"),
            )
            .await
    }
}

#[tokio::test]
async fn settings_get_put_and_person_enforcement() {
    let served = serve(false).await;

    let (status, body) = served.call("GET", "/api/crew/settings", None, false).await;
    assert_eq!(status, 200);
    assert_eq!(body["default_thread_mode"], "team");
    assert_eq!(body["max_parallel_bots"], 4);
    assert_eq!(body["turn_budget"], 20);

    // Without person key -> 403
    let (status, _) = served
        .call(
            "PUT",
            "/api/crew/settings",
            Some(json!({
                "default_thread_mode": "solo",
                "auto_setup_new_projects": false,
                "bot_animations": "reduced",
                "default_roster": [],
                "max_parallel_bots": 3,
                "turn_budget": 15,
                "cleanup_worktrees": true
            })),
            false,
        )
        .await;
    assert_eq!(status, 403);

    // Invalid max_parallel_bots = 0 -> 400
    let (status, _) = served
        .call(
            "PUT",
            "/api/crew/settings",
            Some(json!({
                "default_thread_mode": "team",
                "auto_setup_new_projects": true,
                "bot_animations": "full",
                "default_roster": [],
                "max_parallel_bots": 0,
                "turn_budget": 20,
                "cleanup_worktrees": true
            })),
            true,
        )
        .await;
    assert_eq!(status, 400);

    // Valid write with person key -> 200 and persisted
    let (status, body) = served
        .call(
            "PUT",
            "/api/crew/settings",
            Some(json!({
                "default_thread_mode": "solo",
                "auto_setup_new_projects": false,
                "bot_animations": "reduced",
                "default_roster": [],
                "max_parallel_bots": 5,
                "turn_budget": 30,
                "cleanup_worktrees": false
            })),
            true,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["max_parallel_bots"], 5);

    let (status, body) = served.call("GET", "/api/crew/settings", None, false).await;
    assert_eq!(status, 200);
    assert_eq!(body["default_thread_mode"], "solo");
    assert_eq!(body["bot_animations"], "reduced");
    assert_eq!(body["turn_budget"], 30);
}

#[tokio::test]
async fn profile_probe_save_and_thread_channel_routing() {
    let served = serve(false).await;
    let repo_dir = served.dir.join("sample-repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    std::fs::write(repo_dir.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
    let project = fixtures::add_project(&served.core, &repo_dir.to_string_lossy());

    let profile_url = format!("/api/crew/projects/{project}/profile");
    let probe_url = format!("{profile_url}/probe");

    // Starts Unconfigured
    let (status, body) = served.call("GET", &profile_url, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(body["state"], "unconfigured");

    // Posting on Unconfigured project enters SetupGate (0 LLM calls)
    let (status, body) = served
        .call(
            "POST",
            "/api/crew/threads/th-1/channel/post",
            Some(json!({
                "project_id": project,
                "text": "Implement billing webhooks"
            })),
            true,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["state"], "setup_gate");
    assert_eq!(body["target"]["kind"], "setup_gate");
    assert_eq!(body["llm_routing_calls"], 0);

    // Probe without person key -> 403
    let (status, _) = served.call("POST", &probe_url, None, false).await;
    assert_eq!(status, 403);

    // Probe with person key -> 200 Proposed with rust stack detected
    let (status, body) = served.call("POST", &probe_url, None, true).await;
    assert_eq!(status, 200);
    assert_eq!(body["profile"]["state"], "proposed");
    assert!(
        body["detected_stack"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "rust")
    );

    // Confirming Ready with a nonexistent/unavailable provider is ALWAYS rejected (NoSilentModelSwap).
    let (status, body) = served
        .call(
            "PUT",
            &profile_url,
            Some(json!({
                "project_id": project,
                "state": "ready",
                "stale_reasons": [],
                "default_thread_mode": "team",
                "roster": [
                    {
                        "id": "builder",
                        "name": "Builder",
                        "role": "builder",
                        "face_shape": "squircle",
                        "face_color": "#4F8EF7",
                        "provider": "nonexistent-provider-xyz",
                        "model": "default",
                        "effort": "high",
                        "worktree_isolated": true,
                        "enabled": true
                    }
                ],
                "max_parallel_bots": 4,
                "turn_budget": 20,
                "cleanup_worktrees": true,
                "max_depth": 5,
                "checks": ["cargo test"],
                "detected_stack": ["rust"]
            })),
            true,
        )
        .await;
    assert_eq!(status, 400);
    assert_eq!(body["code"], "invalid_input");

    // Empty enabled roster cannot be confirmed Ready.
    let (status, body) = served
        .call(
            "PUT",
            &profile_url,
            Some(json!({
                "project_id": project,
                "state": "ready",
                "stale_reasons": [],
                "roster": [],
                "max_parallel_bots": 4,
                "turn_budget": 20,
                "cleanup_worktrees": true,
                "max_depth": 1
            })),
            true,
        )
        .await;
    assert_eq!(status, 400);
    assert_eq!(body["code"], "invalid_input");

    // Mismatched body.project_id is rejected.
    let (status, body) = served
        .call(
            "PUT",
            &profile_url,
            Some(json!({
                "project_id": "wrong-project-id",
                "state": "proposed",
                "stale_reasons": [],
                "roster": [],
                "max_parallel_bots": 4,
                "turn_budget": 20,
                "cleanup_worktrees": true,
                "max_depth": 1
            })),
            true,
        )
        .await;
    assert_eq!(status, 400);
    assert_eq!(body["code"], "invalid_input");

    // A saved Proposed profile persists until the person resets it with DELETE.
    let (status, body) = served
        .call(
            "PUT",
            &profile_url,
            Some(json!({
                "project_id": project,
                "state": "proposed",
                "stale_reasons": [],
                "work_mode": "parallel",
                "roster": [],
                "max_parallel_bots": 4,
                "turn_budget": 20,
                "cleanup_worktrees": true,
                "max_depth": 1
            })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{body:?}");
    assert_eq!(body["state"], "proposed");
    assert_eq!(body["work_mode"], "parallel");

    let (status, body) = served.call("GET", &profile_url, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(body["state"], "proposed");
    assert_eq!(body["work_mode"], "parallel");

    let (status, body) = served.call("DELETE", &profile_url, None, true).await;
    assert_eq!(status, 200, "{body:?}");
    assert_eq!(body["state"], "unconfigured");

    let (status, body) = served.call("GET", &profile_url, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(body["state"], "unconfigured");

    // GET /api/crew/threads/th-1/bots returns SetupGate state deterministically.
    let (status, bots_body) = served
        .call("GET", "/api/crew/threads/th-1/bots", None, false)
        .await;
    assert_eq!(status, 200);
    assert_eq!(bots_body["thread_id"], "th-1");
    assert_eq!(bots_body["state"], "setup_gate");
}

#[tokio::test]
async fn sidebar_bot_summary_is_bounded_and_preserves_thread_order() {
    let served = serve(false).await;
    let path = "/api/crew/threads/bot-summary?ids=";
    let url = format!("{path}%5B%22th-2%22%2C%22th-1%22%5D");
    let (status, body) = served.call("GET", &url, None, false).await;
    assert_eq!(status, 200, "{body:?}");
    assert_eq!(body[0]["thread_id"], "th-2");
    assert_eq!(body[1]["thread_id"], "th-1");
    assert_eq!(body[1]["state"], "setup_gate");
    assert_eq!(body[1]["bots"], json!([]));
    let overflow = ["%22th%22"; 13].join("%2C");
    for ids in ["invalid", "%5B%5D", &format!("%5B{overflow}%5D")] {
        let (status, _) = served
            .call("GET", &format!("{path}{ids}"), None, false)
            .await;
        assert_eq!(status, 400);
    }
}

#[tokio::test]
async fn channel_sse_stream_emits_initial_snapshot_with_timestamp_and_live_update() {
    use futures_util::StreamExt;

    let served = serve(false).await;
    let project = fixtures::add_project(&served.core, &served.dir.to_string_lossy());

    let url = format!(
        "http://127.0.0.1:{}/api/crew/threads/th-sse/channel/stream",
        served.port
    );
    let response = reqwest::Client::new()
        .get(url)
        .bearer_auth("token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    let mut stream = response.bytes_stream();

    // 1. Read initial snapshot frame with non-empty RFC 3339 timestamp.
    let first_chunk = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let first_text = String::from_utf8_lossy(&first_chunk);
    assert!(first_text.contains("event: snapshot"), "{first_text}");
    assert!(
        first_text.contains("\"thread_id\":\"th-sse\""),
        "{first_text}"
    );
    assert!(!first_text.contains("\"timestamp\":\"\""), "{first_text}");

    // 2. Post run_solo_once on th-sse -> triggers live "update" SSE event!
    let (status, body) = served
        .call(
            "POST",
            "/api/crew/threads/th-sse/channel/post",
            Some(json!({
                "project_id": project,
                "text": "Explain this repo",
                "run_solo_once": true
            })),
            true,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["state"], "cos_direct");

    let second_chunk = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let second_text = String::from_utf8_lossy(&second_chunk);
    assert!(second_text.contains("event: update"), "{second_text}");
    assert!(
        second_text.contains("\"state\":\"cos_direct\""),
        "{second_text}"
    );
}

#[tokio::test]
async fn remote_caller_is_refused_on_all_crew_channel_writes() {
    let served = serve(true).await;
    let project = fixtures::add_project(&served.core, "/remote-proj");

    for (method, path, body) in [
        (
            "PUT",
            "/api/crew/settings".to_owned(),
            Some(json!({
                "default_thread_mode": "team",
                "auto_setup_new_projects": true,
                "bot_animations": "full",
                "default_roster": [],
                "max_parallel_bots": 4,
                "turn_budget": 20,
                "cleanup_worktrees": true
            })),
        ),
        (
            "POST",
            format!("/api/crew/projects/{project}/profile/probe"),
            None,
        ),
        (
            "DELETE",
            format!("/api/crew/projects/{project}/profile"),
            None,
        ),
        (
            "POST",
            "/api/crew/threads/th-remote/channel/post".to_owned(),
            Some(json!({ "project_id": project, "text": "hello" })),
        ),
        (
            "POST",
            "/api/crew/threads/th-remote/bots/builder/stop".to_owned(),
            None,
        ),
        (
            "PATCH",
            "/api/crew/threads/th-remote/bots/builder/messages/msg-1".to_owned(),
            Some(json!({ "text": "edit" })),
        ),
        (
            "DELETE",
            "/api/crew/threads/th-remote/bots/builder/messages/msg-1".to_owned(),
            None,
        ),
        (
            "POST",
            "/api/crew/threads/th-remote/goal/start".to_owned(),
            Some(json!({"prompt": "test"})),
        ),
        (
            "POST",
            "/api/crew/threads/th-remote/goal".to_owned(),
            Some(json!({"goal_id": "goal-1", "action": "stop"})),
        ),
        (
            "POST",
            "/api/crew/threads/th-remote/stop-all".to_owned(),
            None,
        ),
        (
            "PUT",
            "/api/crew/threads/th-remote/comms-mode".to_owned(),
            Some(json!({ "mode": "tool_only" })),
        ),
    ] {
        let (status, resp) = served.call(method, &path, body, true).await;
        assert_eq!(status, 403, "{method} {path} must be local_only");
        assert_eq!(resp["code"], "local_only");
    }
}

#[tokio::test]
async fn stop_bot_cancels_only_target_bot_and_stop_all_clears_channel_with_person_key() {
    use orbyn_contracts::{
        BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewThreadMode, CrewWorkMode,
        ProjectCrewProfile, ProjectCrewProfileState,
    };

    let served = serve(false).await;
    let project = fixtures::add_project(&served.core, &served.dir.to_string_lossy());
    served.core.store.trust_project(&project, "test").unwrap();
    let thread = fixtures::thread(
        &served.core,
        fixtures::ThreadSeed {
            project_id: &project,
            title: "CoS parent",
            engine: "codex",
            cwd: &served.dir.to_string_lossy(),
            worktree: None,
            parent_thread_id: None,
        },
    );
    // Simulate an active parent Chief of Staff run that MUST NOT be cancelled by Stop Bot!
    let parent_run = fixtures::admit_run(&served.core, &thread.id, "parent task", "test");

    let builder = CrewBotConfig {
        id: "builder".into(),
        name: "Builder".into(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_style: Default::default(),
        face_color: "#4F8EF7".into(),
        provider: "codex".into(),
        model: "default".into(),
        effort: BotEffort::High,
        worktree_isolated: true,
        enabled: true,
        skill_profile: None,
    };
    let reviewer = CrewBotConfig {
        id: "reviewer".into(),
        name: "Reviewer".into(),
        role: CrewBotRole::Reviewer,
        face_shape: BotFaceShape::Hex,
        face_style: Default::default(),
        face_color: "#22C55E".into(),
        provider: "claude".into(),
        model: "default".into(),
        effort: BotEffort::High,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let profile = ProjectCrewProfile {
        project_id: project.clone(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        roster: vec![builder.clone(), reviewer.clone()],
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        updated_at: None,
        bot_sunglasses: Default::default(),
    };

    served
        .core
        .dispatch_bot_delegation_for_test(&thread.id, &profile, &builder, "build feature")
        .unwrap();
    served
        .core
        .dispatch_bot_delegation_for_test(&thread.id, &profile, &reviewer, "review feature")
        .unwrap();
    let sched = served.core.crew_bot_drain();
    sched.try_acquire(&thread.id, "builder", 4).unwrap();
    sched.grant_execution(&thread.id, "builder").unwrap();

    let stop_bot_url = format!("/api/crew/threads/{}/bots/builder/stop", thread.id);
    let stop_all_url = format!("/api/crew/threads/{}/stop-all", thread.id);

    // Without person key -> 403
    let (status, _) = served.call("POST", &stop_bot_url, None, false).await;
    assert_eq!(status, 403);
    let (status, _) = served.call("POST", &stop_all_url, None, false).await;
    assert_eq!(status, 403);

    let goal_url = format!("/api/crew/threads/{}/goal", thread.id);
    let (status, _) = served
        .call(
            "POST",
            &format!("{goal_url}/start"),
            Some(json!({"prompt":"test"})),
            false,
        )
        .await;
    assert_eq!(status, 403);
    let control = json!({"goal_id": "goal-1", "action": "stop"});
    let (status, _) = served.call("POST", &goal_url, Some(control), false).await;
    assert_eq!(status, 403);

    // Stop ONLY builder -> builder pauses ("Stopped"), reviewer stays queued, parent CoS run stays active!
    let (status, body) = served.call("POST", &stop_bot_url, None, true).await;
    assert_eq!(status, 200, "{body}");
    let bots = body["bots"].as_array().unwrap();
    let builder_after = bots.iter().find(|b| b["bot_id"] == "builder").unwrap();
    let reviewer_after = bots.iter().find(|b| b["bot_id"] == "reviewer").unwrap();
    assert_eq!(builder_after["state"], "paused", "{builder_after}");
    assert_eq!(builder_after["status_label"], "Stopped", "{builder_after}");
    assert_eq!(reviewer_after["state"], "queued", "{reviewer_after}");
    let parent_run_after = served.core.store.run(&parent_run.id).unwrap();
    assert!(
        !parent_run_after.state.is_terminal(),
        "Stop Bot must never cancel the parent Chief of Staff run: {parent_run_after:?}"
    );

    // Stop All -> cancels/clears all bots and transitions channel to idle, still leaving parent run alone!
    let (status, body) = served.call("POST", &stop_all_url, None, true).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], "idle", "{body}");
    for bot in body["bots"].as_array().unwrap() {
        assert_eq!(bot["state"], "dormant", "{bot}");
        assert_eq!(bot["queue_depth"], 0, "{bot}");
        assert!(bot["active_task_id"].is_null(), "{bot}");
        assert_eq!(bot["owned_paths"], json!([]), "{bot}");
        assert_eq!(bot["active_tool_calls"], json!([]), "{bot}");
    }
    let parent_run_after_all = served.core.store.run(&parent_run.id).unwrap();
    assert!(!parent_run_after_all.state.is_terminal());
}

#[path = "crew_futures_tests.rs"]
mod futures;
