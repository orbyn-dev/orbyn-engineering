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

/// Per-agent totals group effective local request rows by the Crew bot on the row or its
/// worker run, keep unattributed requests in their own bucket, and mirror the usage report's
/// dedupe: included-in-parent/history/account rows are not added; zero, unknown and currencies
/// stay honest.
#[tokio::test]
async fn agents_aggregate_effective_local_request_rows_by_bot() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    // A local Claude history file covers 2026-12-09, so a stored row marked included_in_history
    // on that day is attribution evidence only and must not be added per agent.
    let claude = dir.path().join("claude-home");
    std::fs::create_dir_all(claude.join("projects/p")).unwrap();
    std::fs::write(
        claude.join("projects/p/s.jsonl"),
        r#"{"timestamp":"2026-12-09T10:00:00Z","message":{"id":"hist-agent-1","model":"claude-sonnet-4-5","usage":{"input_tokens":400,"cache_read_input_tokens":600,"output_tokens":200}}}"#,
    )
    .unwrap();
    let service = support::Service::start(&data, isolated_env(&dir));
    let store = Store::open(&data.join("orbyn.sqlite3"), "fixture").unwrap();
    let project = service.project(&dir.path().join("work"), true).await;

    let chief = service.thread(&project, "claude").await;
    let worker = service.thread(&project, "codex").await;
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
    insert_run("run-chief-1", &chief, "claude", "2026-12-10T10:00:00Z");
    insert_run("run-chief-2", &chief, "claude", "2026-12-10T10:05:00Z");
    insert_run("run-worker-1", &worker, "codex", "2026-12-10T10:10:00Z");
    // The worker's own rows carry no bot: the Crew run member supplies U2 · Builder.
    let crew_task = format!("sha256:{}", "d".repeat(64));
    db.execute(
        "INSERT INTO crew_tasks (id, crew_id, run_id, state, created_at, updated_at)
         VALUES (?1, 'crew-usage', 'crew-run-agents', 'running', '2026-12-10T10:00:00Z', '2026-12-10T10:00:00Z')",
        [&crew_task],
    )
    .unwrap();
    db.execute(
        "INSERT INTO crew_runs (task_id, lead_thread_id, member, worker_thread_id, worktree, base_commit)
         VALUES (?1, ?2, 'U2 · Builder', ?3, '/work', 'abc')",
        rusqlite::params![&crew_task, &chief, &worker],
    )
    .unwrap();

    let at = "2026-12-10T10:00:00Z";
    // Chief of Staff: 1,200 (reported $1.05 USD) + 700 unpriced + 1,000 parent that includes a
    // worker's 300 (the included worker row must not be added to U2).
    let mut chief_one = identity("claude", "claude", "req-chief-1", at);
    chief_one.run = Some("run-chief-1".into());
    chief_one.bot = Some("Chief of Staff".into());
    chief_one.workspace = Some(project.clone());
    chief_one.reported_cost = Some(1.05);
    chief_one.reported_currency = Some("USD".into());
    chief_one.model = Some("claude-sonnet-4-5".into());
    assert!(record(
        &store,
        &chief_one,
        Provider::Anthropic,
        &json!({
            "input_tokens": 400,
            "cache_read_input_tokens": 600,
            "output_tokens": 200
        })
    ));
    let mut chief_two = identity("claude", "claude", "req-chief-2", "2026-12-10T10:05:00Z");
    chief_two.run = Some("run-chief-2".into());
    chief_two.bot = Some("Chief of Staff".into());
    chief_two.workspace = Some(project.clone());
    chief_two.model = Some("claude-sonnet-4-5".into());
    assert!(record(
        &store,
        &chief_two,
        Provider::Anthropic,
        &json!({
            "input_tokens": 700,
            "output_tokens": 0
        })
    ));
    let mut parent = identity("claude", "claude", "req-parent", "2026-12-10T10:05:00Z");
    parent.run = Some("run-chief-2".into());
    parent.bot = Some("Chief of Staff".into());
    parent.workspace = Some(project.clone());
    parent.overlap = Some("includes_children".into());
    parent.model = Some("claude-sonnet-4-5".into());
    let parent_key = request_key(&parent);
    assert!(record(
        &store,
        &parent,
        Provider::Anthropic,
        &json!({
            "input_tokens": 1000,
            "output_tokens": 0
        })
    ));
    let mut included_worker = identity(
        "codex",
        "codex",
        "req-worker-included",
        "2026-12-10T10:10:00Z",
    );
    included_worker.run = Some("run-worker-1".into());
    included_worker.parent_key = Some(parent_key);
    included_worker.overlap = Some("included_in_parent".into());
    included_worker.workspace = Some(project.clone());
    included_worker.model = Some("gpt-5.2-codex".into());
    assert!(record(
        &store,
        &included_worker,
        Provider::Anthropic,
        &json!({
            "input_tokens": 300,
            "output_tokens": 0
        })
    ));

    // U2 · Builder: one counted 600-token request reported in EUR; one history-covered row
    // (included_in_history) and one account-billed row (included_in_account) are not added.
    let mut builder = identity("codex", "codex", "req-builder", "2026-12-10T10:10:00Z");
    builder.run = Some("run-worker-1".into());
    builder.workspace = Some(project.clone());
    builder.reported_cost = Some(0.42);
    builder.reported_currency = Some("EUR".into());
    builder.model = Some("gpt-5.2-codex".into());
    assert!(record(
        &store,
        &builder,
        Provider::Anthropic,
        &json!({
            "input_tokens": 600,
            "output_tokens": 0
        })
    ));
    let mut history = identity("claude", "claude", "req-history", "2026-12-09T10:00:00Z");
    history.bot = Some("U2 · Builder".into());
    history.overlap = Some("included_in_history".into());
    history.model = Some("claude-sonnet-4-5".into());
    assert!(record(
        &store,
        &history,
        Provider::Anthropic,
        &json!({
            "input_tokens": 200,
            "output_tokens": 0
        })
    ));
    let mut account = identity("claude", "claude-billed", "req-account", at);
    account.run = Some("run-worker-1".into());
    account.bot = Some("U2 · Builder".into());
    account.overlap = Some("included_in_account".into());
    account.model = Some("claude-sonnet-4-5".into());
    assert!(record(
        &store,
        &account,
        Provider::Anthropic,
        &json!({
            "input_tokens": 120,
            "output_tokens": 0
        })
    ));

    // Unattributed: 50 tokens with no bot and no run; never folded into a bot.
    let mut stranger = identity("codex", "codex", "req-unattributed", at);
    stranger.model = Some("gpt-5.2-codex".into());
    assert!(record(
        &store,
        &stranger,
        Provider::Anthropic,
        &json!({
            "input_tokens": 50,
            "output_tokens": 0
        })
    ));

    // U1 · Triage: a reported zero charge is a measured $0.00, not missing/unpriced. No run, so
    // turns/threads are Unknown (steps stay known) and the agent carries a coverage note.
    let mut zero = identity("claude", "claude", "req-zero", at);
    zero.bot = Some("U1 · Triage".into());
    zero.reported_cost = Some(0.0);
    zero.reported_currency = Some("USD".into());
    zero.model = Some("claude-haiku-4-5".into());
    assert!(record(
        &store,
        &zero,
        Provider::Anthropic,
        &json!({
            "input_tokens": 10,
            "output_tokens": 0
        })
    ));

    // U4 · Researcher: 1,000 tokens with an unknown split + 200 known output; unpriced; no run.
    let mut unknown = identity("deepseek", "deepseek-api", "req-unknown", at);
    unknown.bot = Some("U4 · Researcher".into());
    unknown.model = Some("deepseek-chat".into());
    assert!(record(
        &store,
        &unknown,
        Provider::DeepSeek,
        &json!({
            "prompt_tokens": 1000,
            "completion_tokens": 200,
            "total_tokens": 1200
        })
    ));

    let page = service.json("/api/usage/agents").await;
    let rows = page["agents"].as_array().unwrap();
    let agent = |name: &str| {
        rows.iter()
            .find(|row| row["agent"] == name)
            .unwrap_or_else(|| panic!("no agent {name} in {page}"))
    };
    assert_eq!(
        rows.iter()
            .map(|row| row["agent"].as_str())
            .collect::<Vec<_>>(),
        [
            Some("Chief of Staff"),
            Some("U4 · Researcher"),
            Some("U2 · Builder"),
            Some("U1 · Triage"),
            None
        ],
        "known agents by tokens, then Unattributed last: {page}"
    );
    let chief_row = agent("Chief of Staff");
    assert_eq!(chief_row["tokens"], 2900);
    assert_eq!(chief_row["input_tokens"], 2100);
    assert_eq!(chief_row["output_tokens"], 200);
    assert_eq!(chief_row["cache_read_tokens"], 600);
    assert_eq!(chief_row["unpriced_tokens"], 1700);
    assert_close(&chief_row["reported_cost"], 1.05, "chief reported cost");
    assert_eq!(chief_row["reported_currency"], "USD");
    assert_eq!(chief_row["estimated_cost"], Value::Null);
    assert_eq!(chief_row["steps"], 3);
    assert_eq!(chief_row["turns"], 2);
    assert_eq!(chief_row["threads"], 1);
    assert_eq!(chief_row["models"], json!(["claude-sonnet-4-5"]));
    assert_eq!(
        chief_row["costs_by_currency"],
        json!([{ "currency": "USD", "tokens": 1200, "estimated_cost": null, "reported_cost": 1.05 }])
    );

    let builder_row = agent("U2 · Builder");
    assert_eq!(
        builder_row["tokens"], 600,
        "included history/account/worker rows are not added"
    );
    assert_eq!(builder_row["steps"], 1);
    assert_eq!(builder_row["turns"], 1);
    assert_eq!(builder_row["threads"], 1);
    assert_close(&builder_row["reported_cost"], 0.42, "builder reported cost");
    assert_eq!(builder_row["reported_currency"], "EUR");
    assert_eq!(builder_row["cost_currency"], Value::Null);
    assert_eq!(
        builder_row["costs_by_currency"],
        json!([{ "currency": "EUR", "tokens": 600, "estimated_cost": null, "reported_cost": 0.42 }])
    );

    let zero_row = agent("U1 · Triage");
    assert_eq!(zero_row["tokens"], 10);
    assert_eq!(
        zero_row["reported_cost"], 0.0,
        "a reported zero charge is a real $0.00"
    );
    assert_eq!(zero_row["unpriced_tokens"], 0);
    assert_eq!(
        zero_row["turns"],
        Value::Null,
        "no run: turns stay Unknown, not 0"
    );
    assert_eq!(zero_row["threads"], Value::Null);
    assert_eq!(zero_row["steps"], 1);
    assert!(
        zero_row["coverage"][0]
            .as_str()
            .unwrap()
            .contains("no run or thread attribution"),
        "{zero_row}"
    );

    let unknown_row = agent("U4 · Researcher");
    assert_eq!(unknown_row["tokens"], 1200);
    assert_eq!(unknown_row["output_tokens"], 200);
    assert_eq!(unknown_row["unknown_tokens"], 1000);
    assert_eq!(unknown_row["input_tokens"], 0);
    assert_eq!(unknown_row["unpriced_tokens"], 1200);
    assert_eq!(unknown_row["estimated_cost"], Value::Null);
    assert_eq!(unknown_row["reported_cost"], Value::Null);
    assert!(
        unknown_row["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note.as_str().unwrap().contains("token-type split"))
    );
    assert_eq!(unknown_row["models"], json!(["deepseek-chat"]));

    let unattributed = rows.last().unwrap();
    assert_eq!(unattributed["agent"], Value::Null);
    assert_eq!(unattributed["tokens"], 50);
    assert_eq!(unattributed["steps"], 1);
    assert_eq!(unattributed["turns"], Value::Null);
    assert_eq!(unattributed["threads"], Value::Null);
    assert_eq!(unattributed["unpriced_tokens"], 50);
    assert_eq!(unattributed["models"], json!(["gpt-5.2-codex"]));

    let coverage = page["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        coverage.contains("effective local request rows only"),
        "{coverage}"
    );
    assert!(
        coverage.contains(
            "3 request rows already counted under a parent, local history, or account billing"
        ),
        "included parent/history/account rows are labelled: {coverage}"
    );
    assert!(
        coverage.contains("1 request has no bot identity and is shown as Unattributed"),
        "{coverage}"
    );
    assert!(
        !coverage.contains("Cursor account billing"),
        "no Cursor statement in this fixture: {coverage}"
    );

    // Provider filter narrows rows before grouping: only Claude rows (Chief, zero-cost U1), no
    // U2/U4/Unattributed rows, and the included count follows the same Claude rows.
    let claude_page = service.json("/api/usage/agents?engine=claude").await;
    let claude_rows = claude_page["agents"].as_array().unwrap();
    assert_eq!(
        claude_rows
            .iter()
            .map(|row| row["agent"].as_str())
            .collect::<Vec<_>>(),
        [Some("Chief of Staff"), Some("U1 · Triage")],
        "{claude_page}"
    );
    assert_eq!(claude_rows[0]["tokens"], 2900);
    assert_eq!(claude_rows[1]["tokens"], 10);
    assert_eq!(
        claude_page["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        "Per-agent totals cover effective local request rows only; aggregated local history, stored run usage without request rows, and account statements are not attributed to an agent.\n2 request rows already counted under a parent, local history, or account billing are not added to any agent."
    );
    let report = service.json("/api/usage").await;
    let engines = report["engines"].as_array().unwrap();
    let report_tokens: u64 = engines.iter().map(engine_tokens).sum();
    let agent_tokens: u64 = rows.iter().map(|r| r["tokens"].as_u64().unwrap()).sum();
    assert_eq!((agent_tokens, report_tokens), (4760, 5960));
}
