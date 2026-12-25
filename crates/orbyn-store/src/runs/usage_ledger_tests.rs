use orbyn_contracts::ThreadUsage;
use serde_json::json;

use super::tests::{insert_run_at, open, thread};
use super::usage_ledger::resolve_effective;
use super::{NewUsageRequest, RunUsageContext, StoredUsageRequest};
use crate::Store;
use crate::migrations;
use crate::testing::TempDir;

fn request(key: &str, account: &str, tokens: u64) -> NewUsageRequest {
    NewUsageRequest {
        request_key: key.into(),
        account: account.into(),
        harness: "claude".into(),
        day: "2026-12-10".into(),
        at: "2026-12-10T01:00:00Z".into(),
        evidence: "provider_response".into(),
        model: Some("claude-sonnet-4".into()),
        input_tokens: Some(tokens),
        total_tokens: Some(tokens),
        ..NewUsageRequest::default()
    }
}

fn sum_total(rows: &[StoredUsageRequest]) -> u64 {
    rows.iter()
        .filter(|row| row.operation == "billable")
        .filter_map(|row| row.total_tokens)
        .sum()
}

#[test]
fn duplicate_requests_dedupe_and_accounts_stay_apart() {
    let (_dir, store, _) = open();
    assert!(
        store
            .record_usage_request(&request("k1", "claude-work", 600))
            .unwrap()
    );
    assert!(
        store
            .record_usage_request(&request("k2", "claude-personal", 400))
            .unwrap()
    );
    // The first call seen again in imported history is the same request.
    let mut imported = request("k1", "claude-work", 600);
    imported.evidence = "history_scan".into();
    assert!(!store.record_usage_request(&imported).unwrap());

    let rows = store.effective_usage_requests(None).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(sum_total(&rows), 1000);
    let mut accounts: Vec<&str> = rows.iter().map(|row| row.account.as_str()).collect();
    accounts.sort();
    assert_eq!(accounts, ["claude-personal", "claude-work"]);
}

#[test]
fn cumulative_snapshots_collapse_to_the_latest_and_replacements_supersede_originals() {
    let (_dir, store, _) = open();
    let snapshot = |key: &str, sequence: u32, total: u64, account: &str| NewUsageRequest {
        request_key: key.into(),
        account: account.into(),
        harness: "codex".into(),
        session: Some("sess-1".into()),
        day: "2026-12-10".into(),
        at: format!("2026-12-10T01:00:0{sequence}Z"),
        evidence: "stream_final".into(),
        request_id: None,
        sequence,
        total_tokens: Some(total),
        semantics: "cumulative".into(),
        ..NewUsageRequest::default()
    };
    for (key, sequence, total) in [("s0", 0, 100), ("s1", 1, 140), ("s2", 2, 140)] {
        assert!(
            store
                .record_usage_request(&snapshot(key, sequence, total, "codex"))
                .unwrap()
        );
    }
    // A new attempt is its own request, billed on top of the first attempt's snapshot.
    let mut next_attempt = request("attempt-1", "codex", 20);
    next_attempt.harness = "codex".into();
    next_attempt.attempt = 1;
    next_attempt.semantics = "increment".into();
    assert!(store.record_usage_request(&next_attempt).unwrap());
    // A context reading is stored for reference but never billable evidence.
    let mut context = request("context-1", "codex", 0);
    context.harness = "codex".into();
    context.operation = "context".into();
    context.semantics = "cumulative".into();
    context.input_tokens = None;
    context.total_tokens = None;
    assert!(store.record_usage_request(&context).unwrap());

    let rows = store.effective_usage_requests(None).unwrap();
    assert_eq!(
        sum_total(&rows),
        160,
        "140 + 20; the repeated 140 and context add nothing"
    );
    let billable: Vec<&StoredUsageRequest> = rows
        .iter()
        .filter(|row| row.operation == "billable")
        .collect();
    assert_eq!(billable.len(), 2);
    assert_eq!(billable[0].total_tokens, Some(140));
    assert_eq!(billable[1].total_tokens, Some(20));

    // A replacement correction supersedes the request it names without rewriting it.
    let original = request("orig", "claude", 1200);
    assert!(store.record_usage_request(&original).unwrap());
    let mut correction = request("orig-fix", "claude", 0);
    correction.input_tokens = Some(400);
    correction.output_tokens = Some(200);
    correction.cache_read_tokens = Some(600);
    correction.total_tokens = Some(1200);
    correction.semantics = "replacement".into();
    correction.replaces_key = Some("orig".into());
    correction.reported_cost = Some(0.002);
    assert!(store.record_usage_request(&correction).unwrap());
    let rows = store.effective_usage_requests(None).unwrap();
    let keys: Vec<&str> = rows.iter().map(|row| row.request_key.as_str()).collect();
    assert!(!keys.contains(&"orig"));
    let fix = rows
        .iter()
        .find(|row| row.request_key == "orig-fix")
        .unwrap();
    assert_eq!(fix.reported_cost, Some(0.002));
    assert_eq!(sum_total(&rows), 1360);
    // The original row is preserved in the table, not rewritten.
    assert!(store.usage_request("orig").unwrap().is_some());
}

#[test]
fn cumulative_snapshots_fall_back_to_run_only_when_session_is_missing() {
    let (_dir, store, _) = open();
    for (key, session, run, tokens) in [
        ("a1", None, Some("a"), 100),
        ("b1", None, Some("b"), 160),
        ("a2", Some(" \t"), Some("a"), 140),
        ("b2", Some(" \t"), Some("b"), 160),
        ("s1", Some("a"), Some("c"), 20),
        ("s2", Some("a"), Some("d"), 30),
        ("unknown1", None, None, 4),
        ("unknown2", Some(""), Some("  "), 5),
        ("unknown3", Some("\u{2003}"), Some("  "), 6),
    ] {
        let mut row = request(key, "claude", tokens);
        row.semantics = "cumulative".into();
        row.session = session.map(str::to_owned);
        row.run = run.map(str::to_owned);
        assert!(store.record_usage_request(&row).unwrap());
    }

    let mut rows = store.effective_usage_requests_page(None, None, 2).unwrap();
    assert_eq!(sum_total(&rows), 300);
    let cursor = rows.last().unwrap().id;
    rows.extend(
        store
            .effective_usage_requests_page(None, Some(cursor), 4)
            .unwrap(),
    );
    let keys: Vec<_> = rows.iter().map(|row| row.request_key.as_str()).collect();
    assert_eq!(keys, ["a2", "b2", "s2", "unknown1", "unknown2", "unknown3"]);
    let raw = store
        .usage_requests_iter(None)
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows, resolve_effective(raw));
}

#[test]
fn ledgered_runs_are_not_added_again_from_run_usage() {
    let (_dir, store, project_id) = open();
    let t = thread(&store, &project_id, "claude", Some("claude-sonnet-4"));
    let run_id = {
        // Insert a completed run with legacy usage through the normal test helper, then read it back.
        insert_run_at(
            &store,
            &t,
            "claude",
            None,
            "2026-12-10T01:00:00Z",
            &ThreadUsage {
                total_tokens: Some(1200),
                context_window: None,
                raw: json!({
                    "model": "claude-sonnet-4",
                    "input_tokens": 400,
                    "cache_read_input_tokens": 600,
                    "output_tokens": 200
                }),
            },
        );
        let reader = store.reader();
        let mut stmt = reader
            .prepare("SELECT id FROM runs WHERE thread_id = ?1")
            .unwrap();
        let id: String = stmt.query_row([&t], |row| row.get(0)).unwrap();
        id
    };
    assert_eq!(store.run_usage_totals(None).unwrap().len(), 1);

    let mut row = request("claude:m1", "claude", 400);
    row.workspace = Some(project_id.clone());
    row.run = Some(run_id.clone());
    row.model = Some("claude-sonnet-4".into());
    row.output_tokens = Some(200);
    row.cache_read_tokens = Some(600);
    row.total_tokens = Some(1200);
    assert!(store.record_usage_request(&row).unwrap());

    assert!(
        store.run_usage_totals(None).unwrap().is_empty(),
        "a run with request-level rows is not counted a second time from runs.usage"
    );
    let rows = store.effective_usage_requests(None).unwrap();
    assert_eq!(sum_total(&rows), 1200);
}

#[test]
fn run_usage_context_records_the_model_captured_at_start() {
    let (_dir, store, project_id) = open();
    let t = thread(&store, &project_id, "claude", Some("claude-sonnet-4"));
    let run = store
        .admit_run(crate::runs::Admission {
            thread_id: &t,
            prompt: "hi",
            actor: "tester",
        })
        .unwrap();
    store
        .record_run_usage_context(
            &run.id,
            &RunUsageContext {
                model: Some("claude-sonnet-4".into()),
                backend: Some("anthropic".into()),
                endpoint: None,
                runtime_version: Some("2.1.0".into()),
            },
        )
        .unwrap();
    let stored = store.run_usage_context(&run.id).unwrap().unwrap();
    assert_eq!(stored.model.as_deref(), Some("claude-sonnet-4"));
    assert_eq!(stored.backend.as_deref(), Some("anthropic"));
}

/// Migration 128 is additive: an older database keeps its history, and old readers still
/// read it after the upgrade.
#[test]
fn migration_128_is_additive_and_preserves_existing_history() {
    let dir = TempDir::new();
    let path = dir.path().join("before-128.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version < 128)
    {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO projects (id, name, path, trusted, is_git, created_at) VALUES ('p1', 'p', '/p', 1, 1, 'now')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at) VALUES ('t1', 'p1', 't', 'claude', '/p', 'now', 'now')",
        [],
    )
    .unwrap();
    let usage = serde_json::to_string(&ThreadUsage {
        total_tokens: Some(1200),
        context_window: None,
        raw: json!({
            "model": "claude-sonnet-4",
            "input_tokens": 400,
            "cache_read_input_tokens": 600,
            "output_tokens": 200
        }),
    })
    .unwrap();
    conn.execute(
        "INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, ended_at, usage)
         VALUES ('r1', 't1', 'claude', 'completed', 'e', '2026-12-10T01:00:00Z', '2026-12-10T01:00:00Z', ?1)",
        [usage],
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path, "epoch-b").unwrap();
    // Old data is unchanged, and old readers still aggregate it with the corrected attribution.
    let totals = store.run_usage_totals(None).unwrap();
    assert_eq!(totals.len(), 1);
    assert_eq!(totals[0].input, 400);
    assert_eq!(totals[0].cache_read, 600);
    assert_eq!(totals[0].output, 200);
    assert_eq!(totals[0].model, "claude-sonnet-4");
    // The new tables exist and are empty rather than backfilled with invented attribution.
    assert!(store.effective_usage_requests(None).unwrap().is_empty());
    // New writes work on the migrated store.
    assert!(
        store
            .record_usage_request(&request("new:1", "claude", 10))
            .unwrap()
    );
    assert_eq!(store.effective_usage_requests(None).unwrap().len(), 1);
}

#[test]
fn resolve_effective_handles_replaced_and_cumulative_rows_without_mutating_input() {
    let rows = |semantics: &str, key: &str, replaces: Option<&str>, total: u64, sequence: u32| {
        StoredUsageRequest {
            id: 0,
            request_key: key.into(),
            workspace: None,
            account: "codex".into(),
            harness: "codex".into(),
            backend: None,
            endpoint: None,
            runtime_version: None,
            session: Some("s1".into()),
            run: None,
            bot: None,
            attempt: 0,
            request_id: None,
            sequence,
            at: "2026-12-10T01:00:00Z".into(),
            day: "2026-12-10".into(),
            evidence: "stream_final".into(),
            activity: "user".into(),
            model: None,
            tier: "standard".into(),
            input_tokens: None,
            output_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            prompt_tokens: None,
            reasoning_tokens: None,
            reasoning_in_output: true,
            total_tokens: Some(total),
            semantics: semantics.into(),
            operation: "billable".into(),
            replaces_key: replaces.map(str::to_owned),
            reported_cost: None,
            reported_currency: None,
            parent_key: None,
            overlap: "none".into(),
            raw_usage: None,
            created_at: "now".into(),
        }
    };
    let mut a = rows("increment", "a", None, 10, 0);
    a.id = 1;
    let mut b = rows("increment", "b", None, 20, 1);
    b.id = 2;
    let mut fix = rows("replacement", "b-fix", Some("b"), 15, 2);
    fix.id = 3;
    let kept = resolve_effective(vec![a, b, fix]);
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0].request_key, "a");
    assert_eq!(kept[1].request_key, "b-fix");
    assert_eq!(kept[1].total_tokens, Some(15));
}
