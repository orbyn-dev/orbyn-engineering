//! Timing of the two reads a person waits on: opening a thread and switching project, against a large store.
//!
//! Ignored by default. Run it on a release build, since a debug build says nothing about latency:
//!
//! ```text
//! cargo test --release -p orbynd --test perf_open_switch -- --ignored --nocapture
//! ```
//!
//! The fixture is two projects, 200 threads in the first and 30 in the second, one thread of 300 turns
//! (5,700 events, 600 messages) and the rest empty. It is written straight into the store while the
//! service is down, so building it takes seconds. Knobs: `PERF_RUNS` (default 30), `PERF_TURNS` (default 300),
//! `PERF_THREADS` (default 200). The test prints one line per measured request with p50 and p95 in
//! milliseconds; it asserts only that the fixture read back whole, never a time.

use crate::support;

use std::time::{Duration, Instant};

use futures_util::StreamExt;
use rusqlite::params;
use serde_json::{Value, json};
use support::{Options, Service, TempDir};

/// A desktop shell's channel, so the person-only setup and trust calls work on a release build.
fn options() -> Options {
    Options {
        args: vec!["--parent-stdin".into()],
        ..Options::default()
    }
}

fn knob(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// Writes the heavy thread's log: per turn a user message, an assistant message in 12 deltas, a tool call
/// and a run, so a thread of `turns` turns holds `turns * 19` events.
fn seed_log(conn: &mut rusqlite::Connection, thread: &str, turns: usize) -> i64 {
    let tx = conn.transaction().unwrap();
    let seq = std::cell::Cell::new(0_i64);
    let ts = "2026-12-01T10:00:00Z";
    {
        let mut event = tx
            .prepare(
                "INSERT INTO thread_events (thread_id, seq, run_id, ts, event) VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .unwrap();
        let mut message = tx
            .prepare(
                "INSERT INTO thread_messages (thread_id, run_key, message_id, seq, role, ts, text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .unwrap();
        let mut run = tx
            .prepare(
                "INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, ended_at)
                 VALUES (?1, ?2, 'codex', 'completed', 'seed', ?3, ?3)",
            )
            .unwrap();
        for turn in 0..turns {
            let run_id = format!("run-{turn:05}");
            let stamp = format!("2026-12-01T10:{:02}:{:02}Z", (turn / 60) % 60, turn % 60);
            run.execute(params![run_id, thread, stamp]).unwrap();
            let mut push = |value: Value| {
                seq.set(seq.get() + 1);
                event
                    .execute(params![thread, seq.get(), run_id, ts, value.to_string()])
                    .unwrap();
            };
            push(json!({ "type": "RUN_STARTED", "threadId": thread, "runId": run_id }));
            let user = format!("user-{turn}");
            let prompt =
                format!("Turn {turn}: please look at the failing test and explain why it flakes.");
            push(json!({ "type": "TEXT_MESSAGE_START", "messageId": user, "role": "user" }));
            push(json!({ "type": "TEXT_MESSAGE_CONTENT", "messageId": user, "delta": prompt }));
            push(json!({ "type": "TEXT_MESSAGE_END", "messageId": user }));
            message
                .execute(params![
                    thread,
                    run_id,
                    user,
                    seq.get() - 2,
                    "user",
                    stamp,
                    prompt
                ])
                .unwrap();
            let call = format!("call-{turn}");
            push(json!({ "type": "TOOL_CALL_START", "toolCallId": call, "toolCallName": "shell" }));
            push(
                json!({ "type": "TOOL_CALL_ARGS", "toolCallId": call, "delta": "{\"command\":\"cargo test --lib\"}" }),
            );
            push(json!({ "type": "TOOL_CALL_END", "toolCallId": call }));
            push(json!({
                "type": "TOOL_CALL_RESULT", "messageId": format!("result-{turn}"), "toolCallId": call,
                "content": "test result: ok. 412 passed; 0 failed; 0 ignored\n".repeat(20),
            }));
            let assistant = format!("assistant-{turn}");
            push(
                json!({ "type": "TEXT_MESSAGE_START", "messageId": assistant, "role": "assistant" }),
            );
            let first = seq.get();
            let mut text = String::new();
            for delta in 0..8 {
                let part = format!(
                    "Part {delta} of the answer to turn {turn}, with some detail about the race. "
                );
                text.push_str(&part);
                push(
                    json!({ "type": "TEXT_MESSAGE_CONTENT", "messageId": assistant, "delta": part }),
                );
            }
            push(json!({ "type": "TEXT_MESSAGE_END", "messageId": assistant }));
            message
                .execute(params![
                    thread,
                    run_id,
                    assistant,
                    first,
                    "assistant",
                    stamp,
                    text
                ])
                .unwrap();
            push(json!({ "type": "RUN_FINISHED", "threadId": thread, "runId": run_id }));
        }
    }
    tx.execute(
        "UPDATE threads SET next_seq = ?2 WHERE id = ?1",
        params![thread, seq.get() + 1],
    )
    .unwrap();
    tx.commit().unwrap();
    seq.get()
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let index = ((sorted.len() as f64 * p).ceil() as usize).clamp(1, sorted.len()) - 1;
    sorted[index]
}

/// Times `work` `runs` times after one untimed warm-up and prints p50 and p95 in milliseconds.
async fn measure<F, Fut>(label: &str, runs: usize, mut work: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = usize>,
{
    let bytes = work().await;
    let mut times = Vec::new();
    for _ in 0..runs {
        let start = Instant::now();
        let got = work().await;
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(got, bytes, "{label}: the answer changed between runs");
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "PERF {label:<46} p50 {:>8.2} ms  p95 {:>8.2} ms  max {:>8.2} ms  bytes {bytes}",
        percentile(&times, 0.5),
        percentile(&times, 0.95),
        times.last().unwrap(),
    );
}

async fn body(service: &Service, path: impl AsRef<str>) -> usize {
    let path = path.as_ref();
    let response = service.get(path).send().await.unwrap();
    assert!(
        response.status().is_success(),
        "{path}: {}",
        response.status()
    );
    response.bytes().await.unwrap().len()
}

/// The thread's whole log over the same stream the client opens it with, until the last frame.
async fn replay(service: &Service, thread: &str, last: i64) -> usize {
    let response = service
        .get(&format!("/api/threads/{thread}/events"))
        .header("Accept", "text/event-stream")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let mut stream = response.bytes_stream();
    let mut parser = orbyn_core::agents::sse::SseParser::default();
    let (mut bytes, mut frames) = (0, 0);
    loop {
        let chunk = tokio::time::timeout(Duration::from_secs(60), stream.next())
            .await
            .expect("replay stalled")
            .expect("replay ended")
            .unwrap();
        bytes += chunk.len();
        for frame in parser.push(&chunk).expect("frames fit the cap") {
            frames += 1;
            let event: Value = serde_json::from_str(&frame).unwrap();
            if event["seq"] == last {
                assert_eq!(frames as i64, last);
                return bytes;
            }
        }
    }
}

#[tokio::test]
#[ignore = "timing run on a large fixture: cargo test --release -p orbynd --test perf_open_switch -- --ignored --nocapture"]
async fn open_a_thread_and_switch_project_on_a_large_store() {
    let runs = knob("PERF_RUNS", 30);
    let turns = knob("PERF_TURNS", 300);
    let threads = knob("PERF_THREADS", 200);
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let service = Service::start(&data, options());
    let (first, second) = (dir.path().join("alpha"), dir.path().join("beta"));
    for folder in [&first, &second] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let alpha = service.project(&first, true).await;
    let beta = service.project(&second, true).await;
    let mut alpha_threads = Vec::new();
    for _ in 0..threads {
        alpha_threads.push(service.thread(&alpha, "codex").await);
    }
    for _ in 0..30 {
        service.thread(&beta, "codex").await;
    }
    let heavy = alpha_threads[threads / 2].clone();
    let light = alpha_threads[0].clone();

    // The store is written while the service is down, then the service reads it back as a restart would.
    let mut service = service;
    service.kill();
    let mut conn = rusqlite::Connection::open(data.join("orbyn.sqlite3")).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")
        .unwrap();
    // This fixture writes directly, bypassing Store's connection setup.
    conn.create_scalar_function(
        "orbyn_search_lower",
        1,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        |ctx| Ok(ctx.get::<String>(0)?.to_lowercase().replace('\0', " ")),
    )
    .unwrap();
    let last = seed_log(&mut conn, &heavy, turns);
    let size: i64 = conn
        .query_row(
            "SELECT page_count * page_size FROM pragma_page_count, pragma_page_size",
            [],
            |row| row.get(0),
        )
        .unwrap();
    drop(conn);
    let service = Service::start(&data, options());
    println!(
        "PERF fixture: 2 projects, {threads}+30 threads, heavy thread {last} events, database {} MB, {runs} runs each",
        size / 1_000_000
    );

    // Project switch: the lists the client reads when the person picks another project.
    measure("GET /api/projects", runs, || {
        body(&service, "/api/projects")
    })
    .await;
    measure(
        &format!("GET /api/threads?project_id (alpha, {threads})"),
        runs,
        || body(&service, format!("/api/threads?project_id={alpha}")),
    )
    .await;
    measure("GET /api/threads?project_id (beta, 30)", runs, || {
        body(&service, format!("/api/threads?project_id={beta}"))
    })
    .await;
    measure("GET /api/threads (every project)", runs, || {
        body(&service, "/api/threads")
    })
    .await;
    measure("GET /api/threads?archived=true", runs, || {
        body(&service, "/api/threads?archived=true")
    })
    .await;

    // Thread open: the thread row, its side reads and the log replay from the start.
    for (name, id) in [("light", &light), ("heavy", &heavy)] {
        measure(&format!("GET /api/threads/{{id}} ({name})"), runs, || {
            body(&service, format!("/api/threads/{id}"))
        })
        .await;
        measure(
            &format!("GET /api/threads/{{id}}/queue ({name})"),
            runs,
            || body(&service, format!("/api/threads/{id}/queue")),
        )
        .await;
        measure(
            &format!("GET /api/threads/{{id}}/checkpoints ({name})"),
            runs,
            || body(&service, format!("/api/threads/{id}/checkpoints")),
        )
        .await;
        measure(
            &format!("GET /api/threads/{{id}}/usage ({name})"),
            runs,
            || body(&service, format!("/api/threads/{id}/usage")),
        )
        .await;
    }
    measure(
        &format!("SSE replay from seq 0 ({last} events)"),
        runs,
        || replay(&service, &heavy, last),
    )
    .await;
    measure("GET /api/search/messages?q=flakes", runs, || {
        body(&service, "/api/search/messages?q=flakes&limit=20")
    })
    .await;

    let thread = service.json(&format!("/api/threads/{heavy}")).await;
    assert_eq!(thread["last_run_state"], "completed");
    assert_eq!(
        service
            .json(&format!("/api/threads?project_id={alpha}"))
            .await
            .as_array()
            .unwrap()
            .len(),
        threads
    );
    service.stop().await;
}
