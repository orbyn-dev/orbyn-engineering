//! Per-session aggregate readings (turns, steps, cache hit, context, timed speed) from request rows.

use super::*;

/// Per-session readings group effective request rows by thread: turns and steps, cumulative
/// tokens, cache hit, context occupancy and timed decode speed, with unknown and measured-zero
/// sessions kept distinct.
#[tokio::test]
async fn sessions_aggregate_request_rows_by_thread_and_keep_unknown_and_zero_apart() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let service = support::Service::start(&data, isolated_env(&dir));
    let store = Store::open(&data.join("orbyn.sqlite3"), "fixture").unwrap();
    let project = service.project(&dir.path().join("work"), true).await;

    let chief = service.thread(&project, "claude").await;
    assert_eq!(
        service
            .patch(&chief, json!({ "title": "Chief thread" }))
            .await
            .0,
        200
    );
    let worker = service.thread(&project, "codex").await;
    assert_eq!(
        service
            .patch(&worker, json!({ "title": "Worker attempt 1" }))
            .await
            .0,
        200
    );
    let silent = service.thread(&project, "claude").await;
    let fresh = service.thread(&project, "claude").await;

    let db = rusqlite::Connection::open(data.join("orbyn.sqlite3")).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    let insert_run = |id: &str, thread: &str, engine: &str, at: &str| {
        db.execute(
            "INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, ended_at)
             VALUES (?1, ?2, ?3, 'completed', 'fixture', ?4, ?4)",
            rusqlite::params![id, thread, engine, at],
        )
        .unwrap();
    };
    insert_run("run-chief-1", &chief, "claude", "2026-12-09T10:00:00Z");
    insert_run("run-chief-2", &chief, "claude", "2026-12-10T10:00:00Z");
    insert_run("run-worker-1", &worker, "codex", "2026-12-10T11:00:00Z");
    insert_run("run-silent-1", &silent, "claude", "2026-12-10T12:00:00Z");
    // The worker rows carry no bot of their own: the session bot comes from the Crew run member.
    let crew_task = format!("sha256:{}", "c".repeat(64));
    db.execute(
        "INSERT INTO crew_tasks (id, crew_id, run_id, state, created_at, updated_at)
         VALUES (?1, 'crew-usage', 'crew-run-usage', 'running', '2026-12-10T11:00:00Z', '2026-12-10T11:00:00Z')",
        [&crew_task],
    )
    .unwrap();
    db.execute(
        "INSERT INTO crew_runs (task_id, lead_thread_id, member, worker_thread_id, worktree, base_commit)
         VALUES (?1, ?2, 'U2 · Builder', ?3, '/work', 'abc')",
        rusqlite::params![&crew_task, &chief, &worker],
    )
    .unwrap();
    let set_context = |thread: &str, used: u64, window: u64| {
        db.execute(
            "UPDATE threads SET usage = ?2 WHERE id = ?1",
            rusqlite::params![
                thread,
                json!({ "total_tokens": used, "context_window": window, "raw": {} }).to_string()
            ],
        )
        .unwrap();
    };
    set_context(&chief, 65_536, 128_000);
    set_context(&worker, 51_200, 128_000);

    // Two turns on the default Claude account: 1,300 + 700 tokens. The first reports cache
    // read 600 of prompt 1,100; the second reports no cache counters (0 read of prompt 700),
    // so the session cache hit is 600 / (1,100 + 700) = 1/3.
    let mut first = identity("claude", "claude", "req-chief-1", "2026-12-09T10:00:00Z");
    first.run = Some("run-chief-1".into());
    first.session = Some("sess-chief".into());
    first.workspace = Some(project.clone());
    assert!(record(
        &store,
        &first,
        Provider::Anthropic,
        &json!({
            "input_tokens": 400,
            "cache_read_input_tokens": 600,
            "cache_creation_input_tokens": 100,
            "output_tokens": 200,
            "model": "claude-sonnet-4-5"
        })
    ));
    let mut second = identity("claude", "claude", "req-chief-2", "2026-12-10T10:00:00Z");
    second.run = Some("run-chief-2".into());
    first.bot = Some("Chief of Staff".into());
    second.bot = Some("Chief of Staff".into());
    second.session = Some("sess-chief".into());
    second.workspace = Some(project.clone());
    assert!(record(
        &store,
        &second,
        Provider::Anthropic,
        &json!({
            "input_tokens": 700,
            "output_tokens": 0,
            "model": "claude-sonnet-4-5"
        })
    ));

    // One Codex turn reported twice as cumulative snapshots 10 s apart: 100 -> 140 output,
    // so the latest reading is 640 tokens at 4 tok/s.
    for (id, at, output, total) in [
        ("req-codex-1", "2026-12-10T11:00:00Z", 100u64, 600u64),
        ("req-codex-2", "2026-12-10T11:00:10Z", 140, 640),
    ] {
        let mut row = identity("codex", "codex", id, at);
        row.run = Some("run-worker-1".into());
        row.session = Some("codex-session".into());
        row.workspace = Some(project.clone());
        assert!(record(
            &store,
            &row,
            Provider::Codex,
            &json!({
                "total": {
                    "inputTokens": 500,
                    "cachedInputTokens": 100,
                    "outputTokens": output,
                    "totalTokens": total
                },
                "modelContextWindow": 200_000
            })
        ));
    }

    let page = service.json("/api/usage/sessions").await;
    let rows = page["sessions"].as_array().unwrap();
    let row = |id: &str| {
        rows.iter()
            .find(|row| row["thread_id"] == id)
            .unwrap_or_else(|| panic!("no session {id} in {page}"))
    };
    let chief_row = row(&chief);
    assert_eq!(chief_row["title"], "Chief thread");
    assert_eq!(
        chief_row["bot"], "Chief of Staff",
        "the session keeps the bot recorded on its request rows"
    );
    assert_eq!(chief_row["engine"], "claude");
    assert_eq!(chief_row["account"], "claude");
    assert_eq!(chief_row["session"], "sess-chief");
    assert_eq!(chief_row["turns"], 2);
    assert_eq!(chief_row["steps"], 2);
    assert_eq!(chief_row["cumulative_tokens"], 2000);
    assert_eq!(chief_row["unknown"], false);
    assert_eq!(chief_row["measured_zero"], false);
    assert_close(&chief_row["cache_hit"], 600.0 / 1800.0, "chief cache hit");
    assert_close(&chief_row["context_percent"], 51.2, "chief context percent");
    assert_eq!(chief_row["context_used_tokens"], 65_536);
    assert_eq!(chief_row["speed_tokens_per_second"], Value::Null);

    let worker_row = row(&worker);
    assert_eq!(
        worker_row["bot"], "U2 · Builder",
        "a worker without a request-row bot falls back to its Crew run member"
    );
    assert_eq!(worker_row["turns"], 1);
    assert_eq!(worker_row["steps"], 1);
    assert_eq!(worker_row["cumulative_tokens"], 640);
    assert_close(&worker_row["cache_hit"], 0.2, "worker cache hit");
    assert_close(&worker_row["speed_tokens_per_second"], 4.0, "worker speed");
    assert_eq!(worker_row["context_used_tokens"], 51_200);
    assert_close(
        &worker_row["context_percent"],
        40.0,
        "worker context percent",
    );

    let silent_row = row(&silent);
    assert_eq!(
        silent_row["bot"],
        Value::Null,
        "a session with no bot attribution stays null"
    );
    assert_eq!(silent_row["unknown"], true);
    assert_eq!(silent_row["measured_zero"], false);
    assert_eq!(silent_row["turns"], Value::Null);
    assert_eq!(silent_row["steps"], Value::Null);
    assert_eq!(silent_row["cumulative_tokens"], Value::Null);
    assert_eq!(silent_row["speed_tokens_per_second"], Value::Null);
    assert!(
        rows.iter()
            .all(|row| row["thread_id"].as_str() != Some(fresh.as_str())),
        "a thread with no runs is not listed by session: {page}"
    );
    let coverage = page["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(coverage.contains("Speed is measured"), "{coverage}");
    assert!(coverage.contains("Context occupancy"), "{coverage}");
    assert!(
        coverage.contains("no reported usage reads Unknown"),
        "{coverage}"
    );

    // A selected thread with no runs is a measured zero; a selected thread with runs and no
    // usage stays Unknown.
    let fresh_page = service
        .json(&format!("/api/usage/sessions?thread={fresh}"))
        .await;
    let fresh_rows = fresh_page["sessions"].as_array().unwrap();
    assert_eq!(fresh_rows.len(), 1, "{fresh_page}");
    assert_eq!(fresh_rows[0]["measured_zero"], true);
    assert_eq!(fresh_rows[0]["unknown"], false);
    assert_eq!(fresh_rows[0]["turns"], 0);
    assert_eq!(fresh_rows[0]["steps"], 0);
    assert_eq!(fresh_rows[0]["cumulative_tokens"], 0);
    assert_eq!(fresh_rows[0]["cache_hit"], Value::Null);
    let silent_page = service
        .json(&format!("/api/usage/sessions?thread={silent}"))
        .await;
    assert_eq!(silent_page["sessions"][0]["unknown"], true);
}
