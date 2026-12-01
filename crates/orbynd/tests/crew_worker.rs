//! A Crew worker's whole turn through the real service. The lead calls `crew_start` over
//! MCP with a brief whose `outcome` carries `[crew-worker:<file>:<summary>]`; the fake
//! Claude worker (the only engine that may take a worker here) writes and commits the file,
//! reports the new commit with `crew_report`, and the task reaches `passed`. The proof reads
//! the task's Run page and the project's own Git, never the store.
//!
//! A worker needs the macOS restriction; elsewhere the core refuses one before it starts.

#![cfg(target_os = "macos")]

mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git, setup, text_of};

const DIRECTIVE: &str = "[crew-worker:note.txt:the note is committed]";

fn options(checkout: &Path) -> Options {
    Options {
        env: vec![
            ("ORBYN_CREW_PREVIEW".to_owned(), "1".to_owned()),
            (
                "ORBYN_FAKE_CHECKOUT".to_owned(),
                checkout.to_string_lossy().into_owned(),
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
async fn a_crew_worker_writes_commits_reports_and_the_task_passes() {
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
        // Codex workers are refused; Claude is the engine that may take a worker here. The
        // fake lists `default`, `fable` and `haiku`, not the router's worker word `sonnet`,
        // so the lead pins a listed model, as a real lead may.
        "engine": { "id": "claude", "model": "default", "assigned_by": "lead" }
    });
    let answer_key = json!({
        "checks": [{
            "id": "chk-ok", "kind": "command", "params": { "run": "exit 0" },
            "proves": "The command exits 0."
        }],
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
    assert_eq!(started["state"], "running", "{started}");
    assert_eq!(started["route"]["engine"], "claude", "{started}");
    let task = started["task"]
        .as_str()
        .unwrap_or_else(|| panic!("the crew_start reply names no task: {started}"));

    let page = passed_task(&service, task).await;
    assert_eq!(page["state"], "passed", "{page}");
    assert_eq!(page["finished"], true, "{page}");
    let commit = page["commit"]
        .as_str()
        .unwrap_or_else(|| panic!("the Run page names no commit: {page}"));
    let commit_object = format!("{commit}^{{commit}}");
    let file_object = format!("{commit}:note.txt");
    run_git(&checkout, &["cat-file", "-e", commit_object.as_str()]);
    run_git(&checkout, &["cat-file", "-e", file_object.as_str()]);
    let message =
        orbyn_core::crew::fixtures::git(&checkout, &["show", "-s", "--format=%B", commit]);
    assert!(
        message.ends_with(&format!("Orbyn-Task: {task}")),
        "the commit message does not end with the trailer: {message}"
    );
}
