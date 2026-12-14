//! Agent history found in the engines' own folders and imported as threads, through
//! the real service, with private history folders.

use crate::support;

use serde_json::json;
use support::{Options, TempDir, setup};

#[tokio::test]
async fn a_saved_codex_session_imports_once_into_its_trusted_project() {
    let dir = TempDir::new();
    let codex_home = dir.path().join("codex-home");
    let claude_home = dir.path().join("claude-home");
    let options = Options {
        env: vec![
            (
                "CODEX_HOME".into(),
                codex_home.to_string_lossy().into_owned(),
            ),
            (
                "CLAUDE_CONFIG_DIR".into(),
                claude_home.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    };
    let (service, _thread) = setup(&dir, options, "codex").await;
    let projects = service.json("/api/projects").await;
    let project = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|project| project["scratch"] != true)
        .unwrap()["path"]
        .as_str()
        .unwrap()
        .to_owned();
    let rollout = codex_home.join("sessions/2026/11/06/rollout-a.jsonl");
    std::fs::create_dir_all(rollout.parent().unwrap()).unwrap();
    let lines = [
        json!({"type": "session_meta", "payload": {"id": "s-1", "cwd": project}}),
        json!({"type": "event_msg", "payload": {"type": "user_message", "message": "Make the build green"}}),
    ];
    let text: Vec<String> = lines.iter().map(ToString::to_string).collect();
    std::fs::write(&rollout, text.join("\n")).unwrap();

    let scan = service.json("/api/history/sessions").await;
    let session = &scan["sessions"][0];
    assert_eq!(session["engine"], "codex");
    assert_eq!(session["title"], "Make the build green");
    assert_eq!(session["importable"], true, "{scan}");
    assert!(session["thread_id"].is_null());

    let body = json!({ "engine": "codex", "session_id": "s-1" });
    let (code, first) = service.send("/api/history/import", body.clone()).await;
    assert_eq!(code, 200, "{first}");
    assert_eq!(first["imported"], true);
    let (_, again) = service.send("/api/history/import", body).await;
    assert_eq!(again["thread_id"], first["thread_id"]);
    assert_eq!(again["imported"], false);
    let thread_id = first["thread_id"].as_str().unwrap();
    let thread = service.json(&format!("/api/threads/{thread_id}")).await;
    assert_eq!(thread["title"], "Make the build green");

    let (code, _) = service
        .send(
            "/api/history/import",
            json!({ "engine": "codex", "session_id": "missing" }),
        )
        .await;
    assert_eq!(code, 404);
    service.stop().await;
}

#[tokio::test]
async fn a_saved_pi_session_is_listed_and_imports_once_resuming_its_session_file() {
    let dir = TempDir::new();
    let pi_dir = dir.path().join("pi-agent");
    let options = Options {
        env: vec![
            (
                "PI_CODING_AGENT_DIR".into(),
                pi_dir.to_string_lossy().into_owned(),
            ),
            (
                "CODEX_HOME".into(),
                dir.path().join("codex-home").to_string_lossy().into_owned(),
            ),
            (
                "CLAUDE_CONFIG_DIR".into(),
                dir.path()
                    .join("claude-home")
                    .to_string_lossy()
                    .into_owned(),
            ),
        ],
        ..Options::default()
    };
    let (service, _thread) = setup(&dir, options, "codex").await;
    let projects = service.json("/api/projects").await;
    let project = projects
        .as_array()
        .unwrap()
        .iter()
        .find(|project| project["scratch"] != true)
        .unwrap()["path"]
        .as_str()
        .unwrap()
        .to_owned();
    let id = "019b0000-0000-7000-8000-0000000000aa";
    let file = pi_dir.join(format!(
        "sessions/--pi-work--/2026-12-05T10-00-00-000Z_{id}.jsonl"
    ));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let lines = [
        json!({"type": "session", "version": 3, "id": id, "timestamp": "2026-12-05T10:00:00.000Z", "cwd": project}),
        json!({"type": "message", "id": "u0", "parentId": null, "timestamp": "2026-12-05T10:00:01.000Z",
            "message": {"role": "user", "content": [{"type": "text", "text": "Say hello"}]}}),
        json!({"type": "message", "id": "a0", "parentId": "u0", "timestamp": "2026-12-05T10:00:02.000Z",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "Hello."}]}}),
    ];
    let text: Vec<String> = lines.iter().map(ToString::to_string).collect();
    std::fs::write(&file, text.join("\n")).unwrap();

    let scan = service.json("/api/history/sessions").await;
    let session = &scan["sessions"][0];
    assert_eq!(session["engine"], "pi", "{scan}");
    assert_eq!(session["title"], "Say hello");
    assert_eq!(session["message_count"], 2);
    assert_eq!(session["updated_at"], "2026-12-05T10:00:02Z");
    assert_eq!(session["importable"], true);

    let body = json!({ "engine": "pi", "session_id": id });
    let (code, first) = service.send("/api/history/import", body.clone()).await;
    assert_eq!(code, 200, "{first}");
    assert_eq!(first["imported"], true);
    let (_, again) = service.send("/api/history/import", body).await;
    assert_eq!(again["thread_id"], first["thread_id"]);
    assert_eq!(again["imported"], false);
    let scan = service.json("/api/history/sessions").await;
    assert_eq!(scan["sessions"][0]["thread_id"], first["thread_id"]);

    // The folder count takes Pi's files too.
    let count = service.json("/api/engines/pi/native-sessions/count").await;
    assert_eq!(count["engine"], "pi", "{count}");
    assert_eq!(count["count"], 1);
    assert_eq!(count["truncated"], false);

    // The imported thread has its earlier messages, read from the Pi file, oldest first.
    let thread_id = first["thread_id"].as_str().unwrap();
    let page = service
        .json(&format!("/api/threads/{thread_id}/earlier"))
        .await;
    assert_eq!(page["source"], "Pi", "{page}");
    assert_eq!(page["total"], 2);
    assert_eq!(page["messages"][0]["role"], "user");
    assert_eq!(page["messages"][0]["text"], "Say hello");
    assert_eq!(page["messages"][1]["role"], "assistant");
    assert_eq!(page["messages"][1]["text"], "Hello.");
    assert!(page["next_before"].is_null());
    service.stop().await;
}
