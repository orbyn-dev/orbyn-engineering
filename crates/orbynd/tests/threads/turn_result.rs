//! The typed turn result (M20) through the real service: the fake engine answers a
//! chosen text, and the run logs exactly its value or one fixed reason.

use crate::support;

use orbyn_core::conversation::runs::result::MAX_RESULT_BYTES;
use serde_json::{Value, json};
use support::{FAKE, Options, Service, TempDir, setup, text_of};

fn engines() -> Options {
    Options {
        env: vec![
            ("ORBYN_CODEX_BIN".to_owned(), FAKE.to_owned()),
            ("ORBYN_CLAUDE_BIN".to_owned(), FAKE.to_owned()),
        ],
        ..Options::default()
    }
}

/// A schema outside native structured output's shape (no `required`, no
/// `additionalProperties: false`), so the run takes the prompt-instruction path.
fn schema() -> Value {
    json!({
        "type": "object",
        "properties": { "n": { "type": "integer" } },
    })
}

async fn project(service: &Service) -> String {
    let projects = service.json("/api/projects").await;
    projects[0]["id"].as_str().unwrap().to_owned()
}

/// A fresh thread that will not generate a title on its first run, so the run's
/// events are not interleaved with a `thread.updated` from that title call.
async fn fresh_thread(service: &Service, project: &str) -> String {
    let thread = service.thread(project, "codex").await;
    name_thread(service, &thread).await;
    thread
}

async fn name_thread(service: &Service, thread: &str) {
    let (status, body) = service
        .patch(thread, json!({ "title": "Turn result" }))
        .await;
    assert_eq!(status, 200, "{body}");
}

/// Sends one run whose fake-engine answer is `[say:<answer>]`, waits for it, and
/// reads the thread's events.
async fn run(
    service: &Service,
    thread: &str,
    answer: &str,
    result_schema: Option<Value>,
) -> Vec<Value> {
    // An answer past the prompt's own length cap is built by the fake engine from `{PAD}`.
    let prompt = match answer.matches("{PAD}").count() {
        0 => format!("[say:{answer}]"),
        _ => format!("[say:{answer}][pad:{}]", MAX_RESULT_BYTES + 1),
    };
    let body = match result_schema {
        Some(schema) => json!({ "prompt": prompt, "result_schema": schema }),
        None => json!({ "prompt": prompt }),
    };
    let (status, run) = service
        .send(&format!("/api/threads/{thread}/runs"), body)
        .await;
    assert_eq!(status, 202, "{run}");
    assert_eq!(service.finished(thread).await, "completed");
    service.all_events(thread).await
}

fn turn_results(events: &[Value]) -> Vec<&Value> {
    events
        .iter()
        .filter(|event| {
            event["event"]["type"] == "CUSTOM" && event["event"]["name"] == "orbyn.turn_result"
        })
        .map(|event| &event["event"]["value"])
        .collect()
}

/// The typed event is the run's last event before it finishes.
fn assert_turn_result(events: &[Value], expected: &Value) {
    let found = turn_results(events);
    assert_eq!(found.len(), 1, "one typed result: {events:#?}");
    assert_eq!(found[0], expected, "the event value: {events:#?}");
    assert!(events.len() >= 2, "the run's events: {events:#?}");
    assert_eq!(
        events.last().unwrap()["event"]["type"],
        "RUN_FINISHED",
        "{events:#?}"
    );
    assert_eq!(
        events[events.len() - 2]["event"]["name"],
        "orbyn.turn_result",
        "the typed result is the last event before the run finishes: {events:#?}"
    );
}

#[tokio::test]
async fn a_matching_answer_is_logged_as_the_value_plain_or_fenced() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, engines(), "codex").await;
    let project = project(&service).await;

    let plain = fresh_thread(&service, &project).await;
    let events = run(&service, &plain, r#"{"n": 42}"#, Some(schema())).await;
    assert_turn_result(&events, &json!({ "ok": true, "value": { "n": 42 } }));

    let fenced = fresh_thread(&service, &project).await;
    let events = run(
        &service,
        &fenced,
        "Here is the result:\n```json\n{\"n\": 7}\n```",
        Some(schema()),
    )
    .await;
    assert_turn_result(&events, &json!({ "ok": true, "value": { "n": 7 } }));
}

#[tokio::test]
async fn each_fixed_reason_is_logged_when_no_value_can_be_read() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, engines(), "codex").await;
    let project = project(&service).await;

    let too_large = "```json\n{\"pad\": \"{PAD}\"}\n```".to_owned();
    let cases = [
        ("there is no JSON here".to_owned(), "no_json"),
        ("```json\n{\"n\": }\n```".to_owned(), "not_valid_json"),
        (
            "```json\n{\"n\": \"not an integer\"}\n```".to_owned(),
            "schema_mismatch",
        ),
        (too_large, "too_large"),
    ];

    for (answer, reason) in cases {
        let thread = fresh_thread(&service, &project).await;
        let events = run(&service, &thread, &answer, Some(schema())).await;
        assert_turn_result(&events, &json!({ "ok": false, "reason": reason }));
    }
}

#[tokio::test]
async fn a_run_without_a_result_schema_logs_no_turn_result() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, engines(), "codex").await;
    name_thread(&service, &thread).await;

    let events = run(&service, &thread, "plain answer", None).await;
    assert_eq!(text_of(&events), "plain answer");
    assert!(turn_results(&events).is_empty(), "{events:#?}");
    assert_eq!(
        events.last().unwrap()["event"]["type"],
        "RUN_FINISHED",
        "{events:#?}"
    );
}
