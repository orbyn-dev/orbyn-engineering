//! `accessibility_audit` with no desktop host, through the real service (parity row #2087). The answer
//! key holds an `accessibility_audit` check next to a passing `command` check. This service registers
//! no desktop browser host, so the audit must not be reported as passed: the Run page shows it as
//! `skipped`, and the task's not-verified lines say the audit was not run, while the command check
//! passes and carries the task to `passed`. The proof reads only the task's Run page.
//!
//! A worker needs the macOS restriction; elsewhere the core refuses one before it starts.

#![cfg(any(target_os = "macos", target_os = "linux"))]

use crate::support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git, setup, text_of};

const DIRECTIVE: &str = "[crew-worker:note.txt:the note is committed]";

/// The fixed limit text of `accessibility_audit` where no desktop host is registered, as recorded in
/// `orbyn_core::crew::checks::ACCEPTED_LIMITS`; the Run page cuts a line at 200 characters.
const AUDIT_NOT_RUN: &str = "An accessibility audit needs the desktop app's browser engine";

fn options(checkout: &Path) -> Options {
    let claude = checkout.parent().unwrap().join("claude");
    std::fs::create_dir_all(&claude).unwrap();
    Options {
        env: vec![
            ("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned()),
            (
                "ORBYN_FAKE_CHECKOUT".to_owned(),
                checkout.to_string_lossy().into_owned(),
            ),
            (
                "CLAUDE_CONFIG_DIR".to_owned(),
                claude.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    }
}

/// A project with one commit, so the worker starts from a real base and its commit lands in
/// the same repository the service reads.
fn project(dir: &TempDir) -> PathBuf {
    let path = dir.path().join("project");
    std::fs::create_dir_all(&path).unwrap();
    run_git(&path, &["init", "-q", "-b", "main"]);
    run_git(&path, &["config", "user.email", "test@example.com"]);
    run_git(&path, &["config", "user.name", "Test"]);
    run_git(&path, &["config", "commit.gpgsign", "false"]);
    std::fs::write(path.join("base.txt"), "base\n").unwrap();
    run_git(&path, &["add", "."]);
    run_git(&path, &["commit", "-q", "-m", "base"]);
    support::canonical(&path)
}

/// Waits on the task's Run page until it is passed, and returns that page. A task that has
/// stopped, is waiting for a person or has failed is a failure with its own read.
async fn passed_task(service: &Service, task: &str) -> Value {
    let path = format!("/api/crew/flow/tasks/{task}/run");
    for _ in 0..1_200 {
        let page = service.json(&path).await;
        match page["state"].as_str().unwrap_or_default() {
            // The state and the result are two writes: wait for the result's commit too.
            "passed" if page["commit"].is_string() => return page,
            "failed" | "changed_approach" | "needs_person" | "stopped" | "cancelled" => {
                panic!("the crew task did not pass: {page}")
            }
            _ => {}
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let page = service.json(&path).await;
    panic!("the crew task did not pass in time: {page}");
}

#[tokio::test]
async fn an_accessibility_audit_without_a_desktop_host_is_skipped_and_never_passed() {
    if !orbyn_core::host::confine::supports_checkout_confinement() {
        return;
    }
    let dir = TempDir::new();
    let checkout = project(&dir);
    let (service, lead) = setup(&dir, options(&checkout), "codex").await;

    let brief = json!({
        "kind": "implement",
        "outcome": format!("Write note.txt, commit it and report it. {DIRECTIVE}"),
        "inputs": [],
        "files": [{ "path": "note.txt", "mode": "write" }],
        "allowed_effects": ["read_repo", "write_leased"],
        "stop_when": ["The note is committed."],
        "budget": { "turns": 10, "minutes": 10 },
        "engine": { "id": "claude", "model": "default", "assigned_by": "lead" }
    });
    let answer_key = json!({
        "checks": [
            {
                "id": "chk-ok", "kind": "command", "params": { "run": "exit 0" },
                "proves": "The command exits 0."
            },
            {
                "id": "chk-a11y", "kind": "accessibility_audit",
                "params": { "url": "http://127.0.0.1:1/" },
                "proves": "The page is readable by assistive technology."
            }
        ],
        "protected_paths": []
    });
    let call = json!({ "brief": brief, "answer_key": answer_key });
    service
        .admit(&lead, &format!("[mcp-call:crew_start]{call}[/mcp-call]"))
        .await;
    assert_eq!(service.finished(&lead).await, "completed");
    let reply = text_of(&service.all_events(&lead).await);
    assert!(reply.contains("tool error=false"), "{reply}");
    let started: Value = serde_json::from_str(
        reply
            .rsplit("tool error=false ")
            .next()
            .expect("the tool reply text")
            .trim(),
    )
    .unwrap_or_else(|error| panic!("the crew_start reply is not JSON ({error}): {reply}"));
    let task = started["task"]
        .as_str()
        .unwrap_or_else(|| panic!("the crew_start reply names no task: {started}"));

    let page = passed_task(&service, task).await;
    assert_eq!(page["finished"], true, "{page}");

    let checks = page["checks"]
        .as_array()
        .expect("the page lists its checks");
    assert_eq!(checks.len(), 2, "{page}");
    let audit: Vec<&Value> = checks
        .iter()
        .filter(|check| {
            check["label"]
                .as_str()
                .is_some_and(|label| label.starts_with("accessibility_audit"))
        })
        .collect();
    assert_eq!(audit.len(), 1, "exactly one audit check: {page}");
    // Neither passed nor failed: the audit did not run.
    assert_eq!(audit[0]["outcome"], "skipped", "{page}");
    let command: Vec<&Value> = checks
        .iter()
        .filter(|check| check["outcome"] != "skipped")
        .collect();
    assert_eq!(command.len(), 1, "{page}");
    assert_eq!(command[0]["outcome"], "pass", "{page}");

    let lines: Vec<&str> = page["not_verified"]
        .as_array()
        .expect("the page lists what no check covered")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("not run by this version") && line.contains(AUDIT_NOT_RUN)),
        "no not-verified line says the audit was not run: {page}"
    );
}
