//! ADE ↔ IDE mode routes (`/api/ide/*`) and shell event delivery (#3335).

use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::support::{Options, Service, TempDir};

/// Reads the next JSON `data:` frame from an SSE response stream.
async fn next_sse_json<T: AsRef<[u8]>>(
    stream: &mut (impl futures_util::Stream<Item = Result<T, reqwest::Error>> + Unpin),
    buf: &mut String,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(pos) = buf.find("\n\n") {
            let block: String = buf.drain(..pos + 2).collect();
            for line in block.lines() {
                if let Some(data) = line.strip_prefix("data:") {
                    let trimmed = data.trim();
                    if !trimmed.is_empty() {
                        return serde_json::from_str(trimmed)
                            .unwrap_or_else(|e| panic!("invalid SSE json {trimmed:?}: {e}"));
                    }
                }
            }
            continue;
        }
        let chunk = tokio::time::timeout_at(deadline, stream.next())
            .await
            .expect("timed out waiting for SSE event")
            .expect("SSE stream ended")
            .expect("SSE chunk error");
        buf.push_str(&String::from_utf8_lossy(chunk.as_ref()));
    }
}

#[tokio::test]
async fn ide_mode_defaults_unavailable_and_refuses_ide_switch() {
    let dir = TempDir::new();
    let service = Service::start(
        dir.path(),
        Options {
            env: vec![("ORBYN_IDE_MODE".to_owned(), String::new())],
            ..Options::default()
        },
    );

    let status = service.json("/api/ide/status").await;
    assert_eq!(status["available"], false);
    assert_eq!(status["mode"], "ade");
    assert_eq!(status["dock"], "docked");
    assert!(status["host"].is_null());
    assert_eq!(
        status["reason"],
        "IDE mode needs the Orbyn desktop IDE shell. Your ADE workspace stays ready here."
    );

    let (code, body) = service
        .send("/api/ide/mode", json!({ "mode": "ide" }))
        .await;
    assert_eq!(code, 400, "{body}");
    assert_eq!(
        body["message"],
        "IDE mode needs the Orbyn desktop IDE shell. Your ADE workspace stays ready here."
    );

    let (code, body) = service
        .send(
            "/api/ide/handoff",
            json!({ "path": "src/lib.rs", "line": 1 }),
        )
        .await;
    assert_eq!(code, 400, "{body}");
    assert_eq!(
        body["message"],
        "IDE mode needs the Orbyn desktop IDE shell. Your ADE workspace stays ready here."
    );

    service.stop().await;
}

#[tokio::test]
async fn ide_mode_switches_and_delivers_shell_events_when_enabled() {
    let dir = TempDir::new();
    let service = Service::start(
        dir.path(),
        Options {
            env: vec![
                ("ORBYN_IDE_MODE".to_owned(), "1".to_owned()),
                ("ORBYN_IDE_HOST".to_owned(), "rscode-gpui".to_owned()),
            ],
            ..Options::default()
        },
    );

    let initial = service.json("/api/ide/status").await;
    assert_eq!(initial["available"], true);
    assert_eq!(initial["mode"], "ade");
    assert_eq!(initial["dock"], "docked");
    assert_eq!(initial["host"], "rscode-gpui");
    assert!(initial["reason"].is_null());

    // Subscribe to shell events before mutating IDE mode.
    let sse = service
        .get("/api/shell/events")
        .send()
        .await
        .expect("connect /api/shell/events");
    assert_eq!(sse.status().as_u16(), 200);
    let mut stream = sse.bytes_stream();
    let mut buf = String::new();

    // Switch ADE -> IDE with dock hidden.
    let (code, to_ide) = service
        .send("/api/ide/mode", json!({ "mode": "ide", "dock": "hidden" }))
        .await;
    assert_eq!(code, 200, "{to_ide}");
    assert_eq!(to_ide["mode"], "ide");
    assert_eq!(to_ide["dock"], "hidden");

    let ev1 = next_sse_json(&mut stream, &mut buf).await;
    assert_eq!(ev1["type"], "ide_mode_changed");
    assert_eq!(ev1["status"]["mode"], "ide");
    assert_eq!(ev1["status"]["dock"], "hidden");

    // Switch IDE -> ADE with dock restored.
    let (code, to_ade) = service
        .send("/api/ide/mode", json!({ "mode": "ade", "dock": "docked" }))
        .await;
    assert_eq!(code, 200, "{to_ade}");
    assert_eq!(to_ade["mode"], "ade");
    assert_eq!(to_ade["dock"], "docked");

    let ev2 = next_sse_json(&mut stream, &mut buf).await;
    assert_eq!(ev2["type"], "ide_mode_changed");
    assert_eq!(ev2["status"]["mode"], "ade");
    assert_eq!(ev2["status"]["dock"], "docked");

    service.stop().await;
}

#[tokio::test]
async fn ide_open_validates_paths_and_hands_off_file_location() {
    let dir = TempDir::new();
    let service = Service::start(
        dir.path(),
        Options {
            env: vec![("ORBYN_IDE_MODE".to_owned(), "1".to_owned())],
            ..Options::default()
        },
    );

    // Rejects parent traversal and empty paths.
    let (code, body) = service
        .send("/api/ide/open", json!({ "path": "../secret" }))
        .await;
    assert_eq!(code, 400, "{body}");

    let (code, body) = service.send("/api/ide/open", json!({ "path": "" })).await;
    assert_eq!(code, 400, "{body}");

    // Subscribe to shell events before valid open.
    let sse = service
        .get("/api/shell/events")
        .send()
        .await
        .expect("connect /api/shell/events");
    assert_eq!(sse.status().as_u16(), 200);
    let mut stream = sse.bytes_stream();
    let mut buf = String::new();

    let (code, opened) = service
        .send(
            "/api/ide/open",
            json!({
                "project_id": "proj-1",
                "path": "src/main.rs",
                "line": 42,
                "column": 5
            }),
        )
        .await;
    assert_eq!(code, 200, "{opened}");
    assert_eq!(opened["mode"], "ide");
    assert_eq!(opened["project_id"], "proj-1");
    assert_eq!(opened["active_file"]["path"], "src/main.rs");
    assert_eq!(opened["active_file"]["line"], 42);
    assert_eq!(opened["active_file"]["column"], 5);

    let ev1 = next_sse_json(&mut stream, &mut buf).await;
    assert_eq!(ev1["type"], "ide_open_file");
    assert_eq!(ev1["request"]["path"], "src/main.rs");
    assert_eq!(ev1["request"]["line"], 42);

    let ev2 = next_sse_json(&mut stream, &mut buf).await;
    assert_eq!(ev2["type"], "ide_mode_changed");
    assert_eq!(ev2["status"]["mode"], "ide");

    service.stop().await;
}

#[tokio::test]
async fn ide_handoff_validates_payload_and_delivers_selection_event() {
    let dir = TempDir::new();
    let service = Service::start(
        dir.path(),
        Options {
            env: vec![("ORBYN_IDE_MODE".to_owned(), "1".to_owned())],
            ..Options::default()
        },
    );

    // Rejects line == 0.
    let (code, body) = service
        .send(
            "/api/ide/handoff",
            json!({
                "path": "src/lib.rs",
                "line": 0
            }),
        )
        .await;
    assert_eq!(code, 400, "{body}");

    // Rejects oversized excerpt (> 16_384 chars).
    let (code, body) = service
        .send(
            "/api/ide/handoff",
            json!({
                "path": "src/lib.rs",
                "line": 10,
                "excerpt": "a".repeat(16_385)
            }),
        )
        .await;
    assert_eq!(code, 400, "{body}");

    // Subscribe to shell events before valid handoff.
    let sse = service
        .get("/api/shell/events")
        .send()
        .await
        .expect("connect /api/shell/events");
    assert_eq!(sse.status().as_u16(), 200);
    let mut stream = sse.bytes_stream();
    let mut buf = String::new();

    let response = service
        .post("/api/ide/handoff")
        .json(&json!({
            "thread_id": "thread-1",
            "project_id": "proj-1",
            "path": "src/lib.rs",
            "line": 12,
            "end_line": 15,
            "excerpt": "let x = 1;",
            "language": "rust",
            "diagnostic": "unused variable: x",
            "prompt": "Fix this warning"
        }))
        .send()
        .await
        .expect("POST /api/ide/handoff");
    assert_eq!(response.status().as_u16(), 204);

    let ev = next_sse_json(&mut stream, &mut buf).await;
    assert_eq!(ev["type"], "ide_selection_handoff");
    assert_eq!(ev["handoff"]["path"], "src/lib.rs");
    assert_eq!(ev["handoff"]["line"], 12);
    assert_eq!(ev["handoff"]["end_line"], 15);
    assert_eq!(ev["handoff"]["diagnostic"], "unused variable: x");
    assert_eq!(ev["handoff"]["prompt"], "Fix this warning");

    service.stop().await;
}
