//! Each driver against the fake engine, over real subprocess pipes and through
//! the real service, so parsing, approvals and cleanup are all exercised.

mod acp;
mod agui_and_tiers;
mod claude;
mod codex;
mod codex_subagents;

use crate::support;

use std::time::Duration;

use serde_json::{Value, json};
use support::{Options, Service, TempDir};

pub(super) fn pid_env(dir: &TempDir) -> (std::path::PathBuf, Options) {
    let file = dir.path().join("pids");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_PID_FILE".into(),
            file.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    (file, options)
}

/// A freshly built binary can take a moment to exec, so wait for the engine
/// itself rather than for a fixed delay.
pub(super) async fn engine_started(pid_file: &std::path::Path) {
    support::poll_until(Duration::from_secs(5), || async {
        std::fs::read_to_string(pid_file)
            .is_ok_and(|text| !text.is_empty())
            .then_some(())
    })
    .await
    .expect("the engine never started");
}

#[cfg(unix)]
fn alive(pid: i32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[cfg(unix)]
pub(super) async fn assert_all_dead(pid_file: &std::path::Path) {
    let text = std::fs::read_to_string(pid_file).unwrap_or_default();
    let pids: Vec<i32> = text.lines().filter_map(|line| line.parse().ok()).collect();
    support::poll_until(Duration::from_secs(3), || async {
        pids.iter().all(|pid| !alive(*pid)).then_some(())
    })
    .await
    .unwrap_or_else(|| panic!("engine processes survived: {pids:?}"));
}

pub(super) async fn wait_running(service: &Service, thread: &str) {
    support::poll_until(Duration::from_secs(10), || async {
        (service.run_state(thread).await == "running").then_some(())
    })
    .await
    .expect("the run never reached running");
}

pub(super) async fn assert_no_reply(service: &Service, thread: &str) {
    assert_eq!(service.finished(thread).await, "failed");
    let events = service.all_events(thread).await;
    let last = events.last().expect("events");
    assert!(
        last["event"]["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("No reply")),
        "{last}"
    );
}

pub(super) async fn custom_engine(service: &Service, tier: &str, target: &str, args: Value) {
    let (status, body) = service
        .send(
            "/api/engines/custom",
            json!({ "id": "custom", "name": "Custom", "tier": tier, "target": target, "args": args }),
        )
        .await;
    assert_eq!(status, 201, "{body}");
}
