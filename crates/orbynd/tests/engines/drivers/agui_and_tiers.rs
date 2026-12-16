use std::time::Duration;

use serde_json::json;

use super::custom_engine;
use super::support::{self, FAKE, Options, Service, TempDir, setup, text_of, types_of};

/// The fake AG-UI agent, stopped with its test.
struct Agent(std::process::Child);

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn agui_thread(dir: &TempDir) -> (Agent, Service, String) {
    let port_file = dir.path().join("agui-port");
    let agent = Agent(
        std::process::Command::new(FAKE)
            .args(["agui", port_file.to_str().unwrap()])
            .spawn()
            .unwrap(),
    );
    let port = support::poll_until(Duration::from_secs(5), || async {
        std::fs::read_to_string(&port_file)
            .ok()
            .filter(|port| !port.is_empty())
    })
    .await
    .expect("agui fake did not start");
    let url = format!("http://127.0.0.1:{port}/");
    let (service, _) = setup(dir, Options::default(), "codex").await;
    custom_engine(&service, "agui", &url, json!([])).await;
    let projects = service.json("/api/projects").await;
    let thread = service
        .thread(projects[0]["id"].as_str().unwrap(), "custom")
        .await;
    (agent, service, thread)
}

#[tokio::test]
async fn agui_agent_streams_and_keeps_unknown_events_visible() {
    let dir = TempDir::new();
    let (_agent, service, thread) = agui_thread(&dir).await;
    service.admit(&thread, "say hi").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    assert_eq!(text_of(&events), "hello from agui");
    assert!(types_of(&events).iter().any(|t| t == "RAW"));
}

#[tokio::test]
async fn agui_interrupt_becomes_an_approval_and_resumes() {
    let dir = TempDir::new();
    let (_agent, service, thread) = agui_thread(&dir).await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;
    assert_eq!(approval["summary"], "Deploy now?");
    service
        .decide(approval["id"].as_str().unwrap(), false)
        .await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    assert_eq!(text_of(&events), "resumed approved=false");
}

#[tokio::test]
async fn an_agui_run_ignores_another_runs_end_frames() {
    let dir = TempDir::new();
    let (_agent, service, thread) = agui_thread(&dir).await;
    service.admit(&thread, "[stray]").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    assert_eq!(text_of(&events), "hello from agui");
}

#[tokio::test]
async fn agui_run_error_fails_the_run() {
    let dir = TempDir::new();
    let (_agent, service, thread) = agui_thread(&dir).await;
    service.admit(&thread, "[fail]").await;
    assert_eq!(service.finished(&thread).await, "failed");
}

#[tokio::test]
async fn terminal_tier_is_labelled_unmanaged_and_runs_in_a_pty() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    custom_engine(&service, "terminal", FAKE, json!(["pty"])).await;
    let engines = service.json("/api/engines").await;
    let custom = engines
        .as_array()
        .unwrap()
        .iter()
        .find(|engine| engine["id"] == "custom")
        .unwrap();
    assert_eq!(custom["capabilities"]["managed"], false);
    assert_eq!(custom["capabilities"]["approvals"], false);
    let projects = service.json("/api/projects").await;
    let thread = service
        .thread(projects[0]["id"].as_str().unwrap(), "custom")
        .await;
    service.admit(&thread, "exit").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    let notice = events
        .iter()
        .find(|event| event["event"]["activityType"] == "unmanaged");
    assert!(notice.is_some());
}

#[tokio::test]
async fn probes_read_version_and_login_without_a_session() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let engines = service.json("/api/engines").await;
    let codex = engines
        .as_array()
        .unwrap()
        .iter()
        .find(|engine| engine["id"] == "codex")
        .unwrap();
    assert_eq!(codex["installed"], true);
    assert_eq!(codex["version"], "0.166.0");
    assert_eq!(codex["support"], "tested");
    assert_eq!(codex["auth"], "logged_in");
    assert_eq!(codex["installer"], "unknown");
    assert!(codex["update_command"].is_null());
}
