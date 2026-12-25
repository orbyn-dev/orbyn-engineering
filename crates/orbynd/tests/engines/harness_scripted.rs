//! Real-service HTTP/SSE integration tests for the opt-in scripted `orbyn-harness` driver.

use crate::support;

use std::time::Duration;

use serde_json::{Value, json};
use support::*;

const HARNESS_ENGINE: &str = "orbyn-harness-scripted";

fn harness_options() -> Options {
    Options {
        env: vec![("ORBYN_HARNESS_SCRIPTED_TEST".into(), "1".into())],
        args: Vec::new(),
    }
}

async fn setup_git_harness(dir: &TempDir) -> (Service, String) {
    let service = Service::start(&dir.path().join("data"), harness_options());
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "-q", "-b", "main"]);
    run_git(&repo, &["config", "user.email", "t@example.com"]);
    run_git(&repo, &["config", "user.name", "T"]);
    std::fs::write(repo.join("README.md"), "harness test\n").unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "init"]);
    let project = service.project(&repo, true).await;
    let thread = service.thread(&project, HARNESS_ENGINE).await;
    (service, thread)
}

#[tokio::test]
async fn scripted_harness_streams_text_and_reconnects_without_duplicate_text() {
    let dir = TempDir::new();
    let (service, thread) = setup_git_harness(&dir).await;

    let _run = service.admit(&thread, "[harness:reconnect]").await;
    let expected = format!("{} final delta", "a".repeat(8 * 1024));
    let events = service.all_events(&thread).await;
    assert_eq!(service.finished(&thread).await, "completed");

    assert_eq!(text_of(&events), expected);
    let finished_count = events
        .iter()
        .filter(|event| event["event"]["type"] == "RUN_FINISHED")
        .count();
    assert_eq!(finished_count, 1, "RUN_FINISHED must appear once");

    // Reconnect mid-stream using Last-Event-ID and verify no text is duplicated or lost.
    let cutoff_seq = events
        .iter()
        .find(|event| {
            event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && !event["event"]["messageId"]
                    .as_str()
                    .unwrap_or_default()
                    .ends_with(":prompt")
        })
        .and_then(|event| event["seq"].as_i64())
        .expect("assistant text delta has seq");
    let before_cutoff: Vec<Value> = events
        .iter()
        .filter(|event| event["seq"].as_i64().unwrap_or_default() <= cutoff_seq)
        .cloned()
        .collect();

    let replayed = service
        .events_until(&thread, Some(cutoff_seq), |event| {
            event["event"]["type"] == "RUN_FINISHED"
        })
        .await;
    assert!(
        replayed
            .iter()
            .all(|event| event["seq"].as_i64().unwrap_or_default() > cutoff_seq),
        "replayed frames must all be strictly after Last-Event-ID: {replayed:?}"
    );
    let before_text = text_of(&before_cutoff);
    let replayed_text = text_of(&replayed);
    assert!(
        !before_text.is_empty(),
        "expected non-empty prefix before cutoff: {before_cutoff:?}"
    );
    assert!(
        !replayed_text.is_empty(),
        "expected non-empty suffix after Last-Event-ID reconnect: {replayed:?}"
    );
    assert_eq!(
        format!("{before_text}{replayed_text}"),
        expected,
        "reconnected stream must not duplicate or drop text"
    );

    let terminal_seq = events
        .last()
        .and_then(|event| event["seq"].as_i64())
        .expect("terminal event has seq");
    let mut tail = service
        .sse(&format!(
            "/api/threads/{thread}/events?after={terminal_seq}"
        ))
        .await;
    assert!(
        tokio::time::timeout(Duration::from_millis(150), tail.next())
            .await
            .is_err(),
        "no post-terminal events may arrive after RUN_FINISHED"
    );

    service.stop().await;
}

#[tokio::test]
async fn scripted_harness_cancel_stops_slow_stream_and_drops_late_output() {
    let dir = TempDir::new();
    let (service, thread) = setup_git_harness(&dir).await;

    let run = service.admit(&thread, "[harness:slow]").await;
    let initial = service
        .events_until(&thread, None, |event| {
            event["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && event["event"]["delta"]
                    .as_str()
                    .is_some_and(|delta| delta.contains("working..."))
        })
        .await;
    assert!(text_of(&initial).contains("working..."));

    let (status, body) = service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(service.finished(&thread).await, "cancelled");

    let events = service.all_events(&thread).await;
    let text = text_of(&events);
    assert!(text.contains("working..."), "{text}");
    assert!(
        !text.contains("LATE_AFTER_CANCEL"),
        "late output after cancel leaked: {text}"
    );

    let terminal_seq = events
        .last()
        .and_then(|event| event["seq"].as_i64())
        .expect("terminal event has seq");
    let mut tail = service
        .sse(&format!(
            "/api/threads/{thread}/events?after={terminal_seq}"
        ))
        .await;
    assert!(
        tokio::time::timeout(Duration::from_millis(150), tail.next())
            .await
            .is_err(),
        "no late or duplicate events may arrive after cancelled terminal frame"
    );

    service.stop().await;
}

#[tokio::test]
async fn scripted_harness_empty_reply_fails_with_no_reply() {
    let dir = TempDir::new();
    let (service, thread) = setup_git_harness(&dir).await;

    let _run = service.admit(&thread, "[harness:empty]").await;
    let events = service.all_events(&thread).await;
    assert_eq!(service.finished(&thread).await, "failed");

    let error_event = events
        .iter()
        .find(|event| event["event"]["type"] == "RUN_ERROR")
        .expect("RUN_ERROR event");
    let message = error_event["event"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("No reply"),
        "expected No reply failure, got: {message}"
    );

    service.stop().await;
}

#[tokio::test]
async fn scripted_harness_leftover_only_shows_leftover_and_fails_with_no_reply() {
    let dir = TempDir::new();
    let (service, thread) = setup_git_harness(&dir).await;

    let _run = service.admit(&thread, "[harness:leftover-only]").await;
    let events = service.all_events(&thread).await;
    assert_eq!(service.finished(&thread).await, "failed");

    assert!(
        text_of(&events).contains("Earlier background note."),
        "leftover text must appear on thread timeline: {events:?}"
    );
    let error_event = events
        .iter()
        .find(|event| event["event"]["type"] == "RUN_ERROR")
        .expect("RUN_ERROR event");
    let message = error_event["event"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("No reply"),
        "expected No reply failure, got: {message}"
    );

    service.stop().await;
}

#[tokio::test]
async fn default_orbynd_does_not_expose_scripted_harness_engine() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());

    let engines = service.json("/api/engines").await;
    let list = engines.as_array().expect("engines array");
    assert!(
        !list.iter().any(|entry| entry["id"] == HARNESS_ENGINE),
        "default orbynd must not list {HARNESS_ENGINE}: {list:?}"
    );

    let folder = dir.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let project = service.project(&folder, true).await;
    let (status, body): (u16, Value) = service
        .send(
            "/api/threads",
            json!({
                "project_id": project,
                "engine": HARNESS_ENGINE,
                "model": null,
                "title": null,
                "worktree": null,
                "skill_profile": null,
            }),
        )
        .await;
    assert!(
        status >= 400,
        "creating a thread with disabled harness driver must fail, got {status}: {body}"
    );

    service.stop().await;
}

#[tokio::test]
async fn scripted_harness_routes_scoped_read_and_denied_edit_without_leaking_internals() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), harness_options());
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "-q", "-b", "main"]);
    run_git(&repo, &["config", "user.email", "t@example.com"]);
    run_git(&repo, &["config", "user.name", "T"]);
    let fixture_text = "alpha-fixture-4308\n";
    std::fs::write(repo.join("notes.txt"), fixture_text).unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "init"]);

    let project = service.project(&repo, true).await;
    let thread = service.thread(&project, HARNESS_ENGINE).await;

    let _run = service
        .admit(&thread, "[harness:read-and-denied-edit:notes.txt]")
        .await;
    let events = service.all_events(&thread).await;
    assert_eq!(service.finished(&thread).await, "completed");

    // Fixture file on disk must remain 100% unchanged.
    assert_eq!(
        std::fs::read_to_string(repo.join("notes.txt")).unwrap(),
        fixture_text
    );

    // Thread events must record both tool calls, both tool results, and the final answer.
    let tool_starts: Vec<&str> = events
        .iter()
        .filter(|e| e["event"]["type"] == "TOOL_CALL_START")
        .filter_map(|e| e["event"]["toolCallName"].as_str())
        .collect();
    assert_eq!(tool_starts, vec!["read_file", "edit_file"]);

    let tool_results: Vec<(&str, &str)> = events
        .iter()
        .filter(|e| e["event"]["type"] == "TOOL_CALL_RESULT")
        .filter_map(|e| {
            Some((
                e["event"]["toolCallId"].as_str()?,
                e["event"]["content"].as_str()?,
            ))
        })
        .collect();
    assert_eq!(
        tool_results.len(),
        2,
        "expected two tool results: {events:?}"
    );
    assert!(
        tool_results[0].1.contains("alpha-fixture-4308"),
        "read_file result missing fixture content: {tool_results:?}"
    );
    assert!(
        tool_results[1].1.contains("read-only mode"),
        "edit_file result missing read-only denial: {tool_results:?}"
    );

    let answer = text_of(&events);
    assert!(
        answer.contains("alpha-fixture-4308"),
        "final answer must cite read content: {answer}"
    );
    assert!(
        answer.contains("Edit denied"),
        "final answer must cite edit denial: {answer}"
    );

    // Verify no internal URLs or tokens leaked into thread events.
    let serialized = serde_json::to_string(&events).unwrap();
    for forbidden in ["127.0.0.1", "mcp?token=", "Bearer "] {
        assert!(
            !serialized.contains(forbidden),
            "thread events must not leak internal marker {forbidden}: {serialized}"
        );
    }

    service.stop().await;
}
