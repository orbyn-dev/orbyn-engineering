use serde_json::{Value, json};

use super::support::{Service, TempDir};
use super::{bot_json, crew_options, init_git_project, put_json, ready_profile_json};

#[tokio::test]
async fn chief_honors_explicit_overrides_and_stale_profile_allows_solo_while_team_gates() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches.jsonl");
    let checkout = init_git_project(&dir, "project");
    let service = Service::start(&dir.path().join("data"), crew_options(&launches));
    let project = service.project(&checkout, true).await;
    service.json("/api/engines/codex/models").await;
    let mut chief = bot_json("chief", "Chief of Staff", "architect", "codex", false);
    chief["model"] = json!("fake-big");
    chief["effort"] = json!("xhigh");
    let builder = bot_json("builder", "Builder", "builder", "codex", false);

    for mode in ["solo", "team"] {
        let (status, saved) = put_json(
            &service,
            &format!("/api/crew/projects/{project}/profile"),
            ready_profile_json(&project, mode, 4, json!([chief, builder])),
        )
        .await;
        assert_eq!(status, 200, "{saved}");

        // 1. Explicit same-engine override is honored on POST /api/threads and Turn 1.
        let (status, overridden) = service
            .send(
                "/api/threads",
                json!({
                    "project_id": project,
                    "engine": "codex",
                    "model": "fake-small",
                    "effort": "low",
                }),
            )
            .await;
        assert_eq!(status, 201, "{overridden}");
        assert_eq!(overridden["model"], "fake-small");
        assert_eq!(overridden["effort"], "low");
        let overridden_id = overridden["id"].as_str().unwrap();
        service
            .admit(overridden_id, "use overridden selection")
            .await;
        assert_eq!(service.finished(overridden_id).await, "completed");
        let launch = service
            .launches()
            .into_iter()
            .rev()
            .find(|row| row["mode"] == "codex-turn")
            .unwrap();
        let turn: Value = serde_json::from_str(launch["args"][0].as_str().unwrap()).unwrap();
        assert_eq!(turn["model"], "fake-small");
        assert_eq!(turn["effort"], "low");

        // 2. Cross-engine override (claude) is honored on POST /api/threads and Turn 1.
        let (status, claude_body) = service
            .send(
                "/api/threads",
                json!({
                    "project_id": project,
                    "engine": "claude",
                }),
            )
            .await;
        assert_eq!(status, 201, "{claude_body}");
        assert_eq!(claude_body["engine"], "claude");
        assert_ne!(claude_body["model"], "fake-big");
        assert_ne!(claude_body["effort"], "xhigh");
        let claude_id = claude_body["id"].as_str().unwrap();
        service.admit(claude_id, "run on claude").await;
        assert_eq!(service.finished(claude_id).await, "completed");
        let claude_events = service.all_events(claude_id).await;
        let claude_selection = claude_events
            .iter()
            .rfind(|event| event["event"]["name"] == "engine.selection")
            .expect("engine.selection logged on claude thread")["event"]["value"]
            .clone();
        assert_ne!(claude_selection["model"], "fake-big", "{claude_selection}");
        assert_ne!(claude_selection["effort"], "xhigh", "{claude_selection}");
    }

    // 3. Stale profile still allows POST /api/threads and Solo mode, while Team mode hits setup_gate.
    let mut stale_profile = ready_profile_json(&project, "team", 4, json!([chief, builder]));
    stale_profile["state"] = json!("stale");
    stale_profile["stale_reasons"] = json!(["Chief needs review"]);
    let (status, saved_stale) = put_json(
        &service,
        &format!("/api/crew/projects/{project}/profile"),
        stale_profile,
    )
    .await;
    assert_eq!(status, 200, "{saved_stale}");
    assert_eq!(saved_stale["state"], "stale", "{saved_stale}");

    let (status, stale_thread_body) = service
        .send(
            "/api/threads",
            json!({
                "project_id": project,
                "engine": "codex",
            }),
        )
        .await;
    assert_eq!(status, 201, "{stale_thread_body}");
    let stale_thread = stale_thread_body["id"].as_str().unwrap();

    let (status, solo_decision) = service
        .send(
            &format!("/api/crew/threads/{stale_thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "run solo on stale profile",
                "mode": "solo",
            }),
        )
        .await;
    assert_eq!(status, 200, "{solo_decision}");
    assert_eq!(solo_decision["state"], "cos_direct", "{solo_decision}");

    let (status, team_decision) = service
        .send(
            &format!("/api/crew/threads/{stale_thread}/channel/post"),
            json!({
                "project_id": project,
                "text": "run team on stale profile",
                "mode": "team",
            }),
        )
        .await;
    assert_eq!(status, 200, "{team_decision}");
    assert_eq!(team_decision["state"], "setup_gate", "{team_decision}");

    // 4. Explicit "default" model and empty/"default" effort sentinels never persist literally.
    for (engine, model_val, effort_val) in [
        ("claude", "default", ""),
        ("claude", "antigravity-default", "default"),
        ("codex", "default", ""),
    ] {
        let (status, body) = service
            .send(
                "/api/threads",
                json!({
                    "project_id": project,
                    "engine": engine,
                    "model": model_val,
                    "effort": effort_val,
                }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        assert_ne!(body["model"], model_val, "{body}");
        assert_ne!(body["model"], "default", "{body}");
        assert!(body["model"].is_null(), "{body}");
        assert!(body["effort"].is_null(), "{body}");
    }

    service.stop().await;
}
