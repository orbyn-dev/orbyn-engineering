//! HTTP route tests for Crew settings, per-project profiles, SetupProber, thread channel routing,
//! delegated bot summaries, and `local_only` / `Person` key enforcement.

use std::path::PathBuf;
use std::sync::Arc;

use orbyn_core::crew::fixtures;
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};

use super::fixture::{Server, TempDir};
use super::router;
use crate::http::AppState;
use crate::http::access::Access;

struct Served {
    port: u16,
    core: Arc<Core>,
    dir: PathBuf,
    _served: Server,
}

async fn serve(remote: bool) -> Served {
    let folder = TempDir::new("orbynd-crew-channel");
    let dir = folder.path().to_owned();
    let mut config = CoreConfig::new(dir.clone(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    let app = router(AppState {
        core: core.clone(),
        access: Arc::new(Access::new("token", vec![], None).with_person_key(Some("person-key"))),
        remote,
        ui_dir: None,
        images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
    });
    let served = Server::start(app, folder);
    let port = served.port();
    Served {
        port,
        core,
        dir,
        _served: served,
    }
}

impl Served {
    async fn call(&self, method: &str, path: &str, body: Option<Value>, key: bool) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let mut request = reqwest::Client::new()
            .request(method.parse().unwrap(), url)
            .bearer_auth("token");
        if key {
            request = request.header("x-orbyn-person", "person-key");
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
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

    let (status, body) = served.call("GET", &profile_url, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(body["state"], "proposed");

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
    ] {
        let (status, resp) = served.call(method, &path, body, true).await;
        assert_eq!(status, 403, "{method} {path} must be local_only");
        assert_eq!(resp["code"], "local_only");
    }
}
