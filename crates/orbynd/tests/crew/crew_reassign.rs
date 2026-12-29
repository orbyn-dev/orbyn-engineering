//! A card dropped on an engine (`POST /api/crew/tasks/{id}/reassign`, #2174) through the real service. A worker needs the macOS
//! restriction, so on this box no worker ever runs; the task that could not start is made the way a lead can make one here: it
//! pins an engine the machine does not have, so `crew_start` stores the task, routes nowhere and leaves it `needs_person` with
//! no run report. That is exactly what the route reads as "could not start".
//!
//! Proved through the HTTP surface and the Run page only: the refusals (an unknown task, an engine the machine does not have,
//! Codex, which may not run crew workers), that a refusal writes nothing, the Needs you item, and the success path (the person's
//! cancel with its audit rows, the message to the lead, a second drop answered `task_busy`).
//!
//! On a platform with no worker confinement (Windows) the success path is not merely unproved, it is unreachable: the core
//! refuses every engine, so the test asserts the clean 409 refusal there instead and says why (#2739).
//!
//! Not reachable here: the new worker. The lead's second `crew_start` on the chosen engine would be refused by the macOS
//! restriction, and the fake lead does not act on the message anyway.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use support::{Options, Service, TempDir, run_git, setup, text_of};

use crate::support;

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

pub(super) fn project(dir: &TempDir) -> PathBuf {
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

pub(super) async fn start_crew_task(
    service: &Service,
    lead: &str,
    brief: Value,
) -> (String, Value) {
    let answer_key = json!({
        "checks": [{
            "id": "chk-ok", "kind": "command", "params": { "run": "exit 0" },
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
    let task = started["task"]
        .as_str()
        .unwrap_or_else(|| panic!("the crew_start reply names no task: {started}"))
        .to_owned();
    (task, started)
}

/// The lead starts one task that pins an engine this machine does not have. Returns the task id and the start's answer.
async fn unstartable_task(service: &Service, lead: &str) -> (String, Value) {
    start_crew_task(
        service,
        lead,
        json!({
            "kind": "implement",
            "outcome": "Write note.txt and commit it.",
            "inputs": [],
            "files": [{ "path": "note.txt", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased"],
            "stop_when": ["The note is committed."],
            "budget": { "turns": 5, "minutes": 10 },
            "engine": { "id": "ghost", "assigned_by": "lead" }
        }),
    )
    .await
}

async fn reassign(service: &Service, task: &str, engine: &str) -> (u16, Value) {
    service
        .send(
            &format!("/api/crew/tasks/{task}/reassign"),
            json!({ "engine": engine }),
        )
        .await
}

async fn cancel_rows(service: &Service) -> usize {
    // The person's cancel is not a row of the lead's thread: read the whole log.
    service
        .json("/api/audit?limit=500")
        .await
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            row["action"]
                .as_str()
                .is_some_and(|a| a.starts_with("crew.task.cancel"))
        })
        .count()
}

#[tokio::test]
async fn a_task_that_could_not_start_is_reassigned_or_refused_through_the_real_route() {
    let dir = TempDir::new();
    let checkout = project(&dir);
    let (service, lead) = setup(&dir, options(&checkout), "codex").await;

    // A task that was never stored: not found, nothing written.
    let (status, body) = reassign(&service, "t-no-such-task", "claude").await;
    assert_eq!(status, 404, "{body}");

    let (task, started) = unstartable_task(&service, &lead).await;
    assert_eq!(started["state"], "needs_person", "{started}");
    assert_eq!(started["routed"], false, "{started}");

    // The Needs you item: the task is waiting, and the card is a could-not-start one.
    let needs = service.json("/api/crew/needs-you").await;
    let item = needs["items"]
        .as_array()
        .and_then(|items| items.iter().find(|i| i.to_string().contains(&task)))
        .unwrap_or_else(|| panic!("no Needs you item for {task}: {needs}"))
        .clone();
    assert!(item.to_string().contains("could_not_start"), "{item}");

    let page = service
        .json(&format!("/api/crew/flow/tasks/{task}/run"))
        .await;
    assert_eq!(page["state"], "needs_person", "{page}");

    // Refusals: an engine the machine does not have, and Codex (not allowed to run crew workers). Each is task_busy with the
    // card's sentence, the task is as it was and nothing was written.
    for engine in ["no-such-engine", "codex"] {
        let (status, body) = reassign(&service, &task, engine).await;
        assert_eq!(status, 409, "{engine}: {body}");
        assert_eq!(body["code"], "task_busy", "{engine}: {body}");
        assert!(
            body["message"]
                .as_str()
                .or_else(|| body["error"].as_str())
                .is_some_and(|m| m.contains("not set up to run crew workers")),
            "{engine}: {body}"
        );
    }
    let page = service
        .json(&format!("/api/crew/flow/tasks/{task}/run"))
        .await;
    assert_eq!(page["state"], "needs_person", "{page}");
    assert_eq!(cancel_rows(&service).await, 0, "nothing was written");

    // A body that names no engine is refused by the contract, not by the core.
    let (status, _) = service
        .send(&format!("/api/crew/tasks/{task}/reassign"), json!({}))
        .await;
    assert!(status == 400 || status == 422, "status {status}");

    // Windows and other platforms without a worker confinement: `host/confine/unsupported.rs`
    // returns `UNSUPPORTED_PLATFORM`, so `crew/gather.rs` marks every engine view `crew_refusal`
    // and `crew/retry_start.rs` admits no engine. The success path below cannot run here. The
    // refusal is real, not a broken test, and is tracked in #2739; what this platform can still
    // check is that the drop is a clean 409 with the card's sentence and writes nothing, not a
    // crash or a stuck row.
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let (status, body) = reassign(&service, &task, "claude").await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["code"], "task_busy", "{body}");
        assert!(
            body["message"]
                .as_str()
                .or_else(|| body["error"].as_str())
                .is_some_and(|m| m.contains("not set up to run crew workers")),
            "{body}"
        );
        let page = service
            .json(&format!("/api/crew/flow/tasks/{task}/run"))
            .await;
        assert_eq!(page["state"], "needs_person", "{page}");
        assert_eq!(cancel_rows(&service).await, 0, "nothing was written");
        service.stop().await;
    }

    // The drop on an engine that can take it: the person's cancel and a message to the lead.
    // Needs a confinement that lets a worker start, so macOS and Linux only (the refusal above).
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let (status, body) = reassign(&service, &task, "claude").await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["task"], task.as_str(), "{body}");
        assert_eq!(body["lead_told"], true, "{body}");
        let page = service
            .json(&format!("/api/crew/flow/tasks/{task}/run"))
            .await;
        assert_eq!(page["state"], "cancelled", "{page}");
        assert!(cancel_rows(&service).await >= 2, "intent and done rows");

        // The lead is asked: its thread takes the note as turns of its own: its first (the crew_start), the cancelled task's final result, then the person's note. The stream replays from the start and ends at the third finish.
        let finishes = std::cell::Cell::new(0);
        let events = service
            .events_until(&lead, None, |event| {
                if matches!(
                    event["event"]["type"].as_str(),
                    Some("RUN_FINISHED" | "RUN_ERROR")
                ) {
                    finishes.set(finishes.get() + 1);
                }
                finishes.get() >= 3
            })
            .await;
        let note = serde_json::to_string(&events).unwrap();
        assert!(
            note.contains("could not start")
                && note.contains(&task)
                && note.contains("engine claude"),
            "the lead was not asked: {note}"
        );

        // A second drop: the task is cancelled now, so it did not "start" as the route reads it, and nothing more is written.
        let rows = cancel_rows(&service).await;
        let (status, body) = reassign(&service, &task, "claude").await;
        assert_eq!(
            (status, body["code"].as_str()),
            (409, Some("task_busy")),
            "{body}"
        );
        assert_eq!(cancel_rows(&service).await, rows);
        service.stop().await;
    }
}
