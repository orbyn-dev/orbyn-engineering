//! Integration tests for the live Chief of Staff coordinator context injection,
//! Crew thread-channel bot drain execution, SSE live updates, failure handling
//! without silent model swap, FIFO / `max_parallel_bots` draining, and `crew_delegate`
//! depth-1 enforcement against the real `orbynd` service and `orbyn-fake-engine`.

mod builders;
mod cos_effort;
mod cos_override;
mod delegation;
mod effort_inherit;
mod goals;
mod models_effort;
mod permissions;
mod routing;

use crate::support::{self, Options, Service, TempDir, run_git};

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
pub(super) fn init_git_project(dir: &TempDir, name: &str) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::create_dir_all(&path).unwrap();
    run_git(&path, &["init", "-q", "-b", "main"]);
    run_git(&path, &["config", "user.email", "test@example.com"]);
    run_git(&path, &["config", "user.name", "Test"]);
    run_git(&path, &["config", "commit.gpgsign", "false"]);
    std::fs::write(path.join("README.md"), "# Demo\n").unwrap();
    run_git(&path, &["add", "."]);
    run_git(&path, &["commit", "-q", "-m", "initial"]);
    support::canonical(&path)
}

pub(super) fn crew_options(launch_file: &Path) -> Options {
    Options {
        env: vec![
            ("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned()),
            (
                "ORBYN_FAKE_LAUNCH_FILE".to_owned(),
                launch_file.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    }
}

pub(super) async fn put_json(service: &Service, path: &str, body: Value) -> (u16, Value) {
    let mut request = service
        .client
        .put(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .json(&body);
    if let Some(key) = &service.person_key {
        request = request.header("x-orbyn-person", key);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

pub(super) fn ready_profile_json(
    project_id: &str,
    mode: &str,
    max_parallel_bots: u32,
    roster: Value,
) -> Value {
    json!({
        "project_id": project_id,
        "state": "ready",
        "stale_reasons": [],
        "default_thread_mode": mode,
        "roster": roster,
        "max_parallel_bots": max_parallel_bots,
        "turn_budget": 20,
        "cleanup_worktrees": true,
        "max_depth": 1,
        "checks": [],
        "detected_stack": []
    })
}

pub(super) fn bot_json(id: &str, name: &str, role: &str, provider: &str, isolated: bool) -> Value {
    // Non-effort fixtures use the engine default: a legacy six-label effort with no exact
    // model+options match is held by the selection resolver rather than silently defaulted.
    let effort = "default";
    json!({
        "id": id,
        "name": name,
        "role": role,
        "face_shape": "squircle",
        "face_color": "#4F8EF7",
        "provider": provider,
        "model": "default",
        "effort": effort,
        "worktree_isolated": isolated,
        "enabled": true
    })
}

pub(super) fn codex_thread_instructions(service: &Service) -> Vec<String> {
    service
        .launches()
        .into_iter()
        .filter(|launch| launch["mode"] == "codex-thread")
        .filter_map(|launch| {
            let raw = launch["args"].as_array()?.first()?.as_str()?;
            let params: Value = serde_json::from_str(raw).ok()?;
            params["developerInstructions"].as_str().map(str::to_owned)
        })
        .collect()
}

pub(super) fn codex_turn_prompts(service: &Service) -> Vec<String> {
    service
        .launches()
        .into_iter()
        .filter(|launch| launch["mode"] == "codex-turn")
        .filter_map(|launch| {
            let raw = launch["args"].as_array()?.first()?.as_str()?;
            let params: Value = serde_json::from_str(raw).ok()?;
            params["input"][0]["text"].as_str().map(str::to_owned)
        })
        .collect()
}

pub(super) async fn wait_for_bot(
    service: &Service,
    thread_id: &str,
    bot_id: &str,
    predicate: impl Fn(&Value) -> bool,
) -> Value {
    if let Some(bot) = support::poll_until(Duration::from_secs(30), || async {
        let bots_resp = service
            .json(&format!("/api/crew/threads/{thread_id}/bots"))
            .await;
        bots_resp["bots"]
            .as_array()
            .and_then(|list| list.iter().find(|entry| entry["bot_id"] == bot_id))
            .filter(|bot| predicate(bot))
            .cloned()
    })
    .await
    {
        return bot;
    }
    let last = service
        .json(&format!("/api/crew/threads/{thread_id}/bots"))
        .await;
    panic!("bot '{bot_id}' on thread '{thread_id}' did not satisfy predicate in time: {last}");
}

/// Have the fake parent make a real, scoped MCP call. Escape worker directives
/// in the JSON so only the delegated engine sees [hang], [approve], etc.
async fn delegate(service: &Service, thread: &str, bot: &str, text: &str) {
    delegate_batch(service, thread, &[(bot, text)]).await;
}

async fn delegate_batch(service: &Service, thread: &str, tasks: &[(&str, &str)]) {
    let instruction = tasks
        .iter()
        .map(|(bot, text)| {
            let args = json!({"bot":bot, "prompt":text})
                .to_string()
                .replace('[', r"\u005b");
            format!("[mcp-call:crew_delegate]{args}[/mcp-call]")
        })
        .collect::<String>();
    // A worker can finish just before the Chief starts an automatic summary.
    // Retry only rejected turns, never an accepted handoff.
    let path = format!("/api/threads/{thread}/runs");
    support::poll_until(Duration::from_secs(15), || async {
        let (status, body) = service.send(&path, json!({"prompt":instruction})).await;
        if status == 409 && body["code"] == "thread_busy" {
            return None;
        }
        assert_eq!(status, 202, "{body}");
        Some(())
    })
    .await
    .expect("the Chief should finish its automatic summary");
    assert_eq!(service.finished(thread).await, "completed");
}
