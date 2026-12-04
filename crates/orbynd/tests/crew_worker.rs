//! A Crew worker's whole turn through the real service. The lead calls `crew_start` over
//! MCP with a brief whose `outcome` carries `[crew-worker:<file>:<summary>]`; the fake
//! Claude worker (the only engine that may take a worker here) writes and commits the file,
//! reports the new commit with `crew_report`, and the task reaches `passed`. The proof reads
//! the task's Run page and the project's own Git, never the store. The same fake worker with a
//! failing check and a one-turn budget is stopped by the core for its budget.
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

/// Waits on the task's Run page until it is stopped, and returns that page. Any other end is a
/// failure with its own read.
async fn stopped_task(service: &Service, task: &str) -> Value {
    let path = format!("/api/crew/flow/tasks/{task}/run");
    for _ in 0..1_200 {
        let page = service.json(&path).await;
        match page["state"].as_str().unwrap_or_default() {
            "stopped" => return page,
            "passed" | "failed" | "needs_person" | "cancelled" => {
                panic!("the crew task did not stop: {page}")
            }
            _ => {}
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let page = service.json(&path).await;
    panic!("the crew task did not stop in time: {page}");
}

/// The lead starts one worker task through `crew_start` and returns the task's id. `outcome` is
/// the brief's outcome (it carries the fake worker's directives), `run` the one check's command.
async fn start_task(service: &Service, lead: &str, outcome: &str, run: &str, turns: u32) -> String {
    let brief = json!({
        "kind": "implement",
        "outcome": outcome,
        "inputs": [],
        "files": [{ "path": "note.txt", "mode": "write" }],
        "allowed_effects": ["read_repo", "write_leased"],
        "stop_when": ["The note is committed."],
        "budget": { "turns": turns, "minutes": 10 },
        // Codex workers are refused; Claude is the engine that may take a worker here. The
        // fake lists `default`, `fable` and `haiku`, not the router's worker word `sonnet`,
        // so the lead pins a listed model, as a real lead may.
        "engine": { "id": "claude", "model": "default", "assigned_by": "lead" }
    });
    let answer_key = json!({
        "checks": [{
            "id": "chk-ok", "kind": "command", "params": { "run": run },
            "proves": "The command exits 0."
        }],
        "protected_paths": []
    });
    let call = json!({ "brief": brief, "answer_key": answer_key });
    service
        .admit(lead, &format!("[mcp-call:crew_start]{call}[/mcp-call]"))
        .await;
    assert_eq!(service.finished(lead).await, "completed");
    let reply = text_of(&service.all_events(lead).await);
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
    started["task"]
        .as_str()
        .unwrap_or_else(|| panic!("the crew_start reply names no task: {started}"))
        .to_owned()
}

/// Starts the passing task (writes `note.txt`, one passing check) and waits for its Run page to
/// say passed.
async fn passing_task(service: &Service, lead: &str) -> (String, Value) {
    let outcome = format!("Write note.txt, commit it and report it. {DIRECTIVE}");
    let task = start_task(service, lead, &outcome, "exit 0", 10).await;
    let page = passed_task(service, &task).await;
    (task, page)
}

#[tokio::test]
async fn a_crew_worker_writes_commits_reports_and_the_task_passes() {
    let dir = TempDir::new();
    let checkout = project(&dir);
    let (service, lead) = setup(&dir, options(&checkout), "codex").await;

    let (task, page) = passing_task(&service, &lead).await;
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

/// M25: the passed task's one EvalHistory sample answers ids and enums only, the outcome is
/// written once, and a task nothing stored is `404 not_found`.
#[tokio::test]
async fn a_passed_crew_task_answers_its_one_recorded_outcome_and_an_unknown_task_is_not_found() {
    let dir = TempDir::new();
    let checkout = project(&dir);
    let (service, lead) = setup(&dir, options(&checkout), "codex").await;

    let (task, _) = passing_task(&service, &lead).await;
    let path = format!("/api/crew/tasks/{task}/samples");
    // The outcome is written with the move to passed, which the Run page's result may trail.
    let mut first = service.json(&path).await;
    for _ in 0..200 {
        if first["samples"][0]["outcome"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        first = service.json(&path).await;
    }
    assert_eq!(first["task_id"], task.as_str(), "{first}");
    let samples = first["samples"].as_array().expect("a samples list");
    assert_eq!(samples.len(), 1, "{first}");
    let sample = &samples[0];
    assert_eq!(sample["task_id"], task.as_str(), "{first}");
    assert_eq!(sample["kind"], "implement", "{first}");
    assert_eq!(sample["outcome"], "passed", "{first}");
    assert_eq!(sample["stop_reason"], Value::Null, "{first}");
    assert_eq!(sample["engine"], "claude", "{first}");
    assert!(sample["finished_at"].is_string(), "{first}");
    // Ids and enums only: the brief's words never appear in the answer.
    assert!(!first.to_string().contains("Write note.txt"), "{first}");

    assert_eq!(service.json(&path).await, first, "a second read differs");

    let response = service
        .get("/api/crew/tasks/sha256:none/samples")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "not_found", "{body}");
}

/// M25: a lesson a person wrote reaches the task's brief, and the task's one sample says so
/// by id: `had_lessons` is true and `lesson_ids` names the lesson, the answer still carries no
/// lesson text. A second task in a project with no lesson records none.
#[tokio::test]
async fn a_lesson_that_reaches_a_crew_brief_is_named_by_id_in_the_task_sample() {
    const TEXT: &str = "Keep the commit message to one short line.";
    let dir = TempDir::new();
    let checkout = project(&dir);
    let (service, lead) = setup(&dir, options(&checkout), "codex").await;
    let projects = service.json("/api/projects").await;
    let project_id = projects[0]["id"].as_str().expect("the project").to_owned();

    let (status, lesson) = service
        .send(
            "/api/crew/lessons",
            json!({ "scope": "repo", "repo": project_id, "text": TEXT }),
        )
        .await;
    assert!(status == 200 || status == 201, "{status} {lesson}");
    let lesson_id = lesson["id"].as_str().expect("the lesson id").to_owned();

    let (task, _) = passing_task(&service, &lead).await;
    let path = format!("/api/crew/tasks/{task}/samples");
    let mut read = service.json(&path).await;
    for _ in 0..200 {
        if read["samples"][0]["outcome"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        read = service.json(&path).await;
    }
    let sample = &read["samples"][0];
    assert_eq!(sample["outcome"], "passed", "{read}");
    assert_eq!(sample["had_lessons"], true, "{read}");
    assert_eq!(sample["lesson_ids"], json!([lesson_id]), "{read}");
    // Ids and enums only: the lesson's words never appear in the answer.
    assert!(!read.to_string().contains("one short line"), "{read}");
}

/// M23 (1): a worker whose one check fails, with a brief of one turn, has spent its budget when
/// the verification fails (`settle_failure`), so the task stops with the reason `budget` (no
/// `stop_detail`: only a second worker death has one). The Run page carries no stop reason or
/// sentence; the sentence is the needs-you item's `reason`, which lists a task the service
/// stopped for its budget (`tripwire_stop`).
#[tokio::test]
async fn a_crew_worker_that_spends_its_turn_budget_is_stopped_for_it() {
    let dir = TempDir::new();
    let checkout = project(&dir);
    let (service, lead) = setup(&dir, options(&checkout), "codex").await;

    let outcome = format!("Write note.txt, commit it and report it. {DIRECTIVE}");
    let task = start_task(&service, &lead, &outcome, "exit 1", 1).await;

    let page = stopped_task(&service, &task).await;
    assert_eq!(page["state"], "stopped", "{page}");
    assert_eq!(page["finished"], true, "{page}");

    // The worker reported once and its check failed, which spent the one turn: base plus one worker commit.
    let count = orbyn_core::crew::fixtures::git(&checkout, &["rev-list", "--count", "HEAD"]);
    assert_eq!(count.trim(), "2", "base plus the worker's one turn");

    let mut samples = service
        .json(&format!("/api/crew/tasks/{task}/samples"))
        .await;
    for _ in 0..200 {
        if samples["samples"][0]["outcome"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        samples = service
            .json(&format!("/api/crew/tasks/{task}/samples"))
            .await;
    }
    assert_eq!(samples["samples"][0]["outcome"], "stopped", "{samples}");
    assert_eq!(samples["samples"][0]["stop_reason"], "budget", "{samples}");

    // The Flow row names the state and a typed detail only a second worker death sets.
    let flow = service.json(&format!("/api/crew/flow/tasks/{task}")).await;
    assert_eq!(flow["row"]["state"], "stopped", "{flow}");
    assert!(flow["row"]["stop_detail"].is_null(), "{flow}");

    let waiting = service.json("/api/crew/needs-you").await;
    let item = waiting["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == task.as_str()))
        .unwrap_or_else(|| panic!("the stopped task is not in needs-you: {waiting}"));
    assert_eq!(item["kind"], "tripwire_stop", "{item}");
    assert_eq!(
        item["reason"], "The task used up its budget, so the worker stopped.",
        "{item}"
    );
    assert_eq!(item["dismissible"], true, "{item}");
}
