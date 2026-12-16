use std::path::PathBuf;

use orbyn_contracts::ModelPrice;
use rusqlite::Connection;

use super::*;
use crate::agents::usage::summarize::{Entry, Source, summarize_entries};

#[test]
fn filename_and_dir_discovery_prioritize_primary_db() {
    assert!(is_opencode_db_filename("opencode.db"));
    assert!(is_opencode_db_filename("opencode-dev.db"));
    assert!(is_opencode_db_filename("opencode-staging_2.db"));
    assert!(!is_opencode_db_filename("opencode-.db"));
    assert!(!is_opencode_db_filename("opencode.db-wal"));
    assert!(!is_opencode_db_filename("other.db"));
    assert!(!is_opencode_db_filename("opencode.sqlite"));

    let dir = crate::testing::TempDir::new();
    std::fs::write(dir.path().join("opencode-zeta.db"), b"").unwrap();
    std::fs::write(dir.path().join("opencode.db"), b"").unwrap();
    std::fs::write(dir.path().join("opencode-alpha.db"), b"").unwrap();
    std::fs::write(dir.path().join("opencode.db-wal"), b"").unwrap();
    std::fs::write(dir.path().join("ignored.db"), b"").unwrap();

    let dbs = find_db_files(&[dir.path().to_path_buf()]);
    let names: Vec<&str> = dbs
        .iter()
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()))
        .collect();
    assert_eq!(
        names,
        ["opencode.db", "opencode-alpha.db", "opencode-zeta.db"]
    );

    let multi = discover_data_dirs_from(Some(" /a , /b , "), Some(PathBuf::from("/default")));
    assert_eq!(multi, [PathBuf::from("/a"), PathBuf::from("/b")]);
    let fallback = discover_data_dirs_from(None, Some(PathBuf::from("/default")));
    assert_eq!(fallback, [PathBuf::from("/default")]);
}

#[test]
fn scans_v1_message_table_with_reasoning_and_cache_tokens() {
    let dir = crate::testing::TempDir::new();
    let db_path = dir.path().join("opencode.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);",
    )
    .unwrap();
    let ts_ms: i64 = 1_760_000_000_000; // 2025-10-09
    conn.execute(
        "INSERT INTO message VALUES (?1, ?2, ?3, ?4)",
        (
            "m1",
            "s1",
            ts_ms,
            r#"{"role":"assistant","modelID":"claude-sonnet-4","providerID":"anthropic","tokens":{"input":100,"output":50,"reasoning":25,"cache":{"read":40,"write":10}},"cost":0.02,"time":{"created":1760000000000}}"#,
        ),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO message VALUES (?1, ?2, ?3, ?4)",
        (
            "m2",
            "s1",
            ts_ms,
            r#"{"role":"user","tokens":{"input":999}}"#,
        ),
    )
    .unwrap();
    drop(conn);

    let rows = scan_db(&db_path).expect("v1 db scans");
    assert_eq!(rows.len(), 1);
    let (key, day, model, tokens) = &rows[0];
    assert_eq!(key, "v1:m1");
    assert_eq!(day, "2025-10-09");
    assert_eq!(model, "claude-sonnet-4");
    assert_eq!(
        *tokens,
        Tokens {
            input: 100,
            output: 75,
            cache_read: 40,
            cache_write: 10,
        }
    );
}

#[test]
fn scans_v2_session_message_and_deduplicates_forked_sessions() {
    let dir = crate::testing::TempDir::new();
    let db_path = dir.path().join("opencode.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, fork_session_id TEXT, fork_boundary INTEGER, time_created INTEGER);
         CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT, seq INTEGER, type TEXT, time_created INTEGER, data TEXT);",
    )
    .unwrap();
    let ts: i64 = 1_760_000_000; // 2025-10-09
    // s2 forked from s1 at seq 2; s3 forked from s2 at seq 3
    conn.execute("INSERT INTO session_v2 VALUES ('s1', NULL, NULL, ?1)", [ts])
        .unwrap();
    conn.execute("INSERT INTO session_v2 VALUES ('s2', 's1', 2, ?1)", [ts])
        .unwrap();
    conn.execute("INSERT INTO session_v2 VALUES ('s3', 's2', 3, ?1)", [ts])
        .unwrap();

    let assistant = r#"{"model":{"id":"glm-5","providerID":"opencode-go"},"tokens":{"input":10,"output":20,"reasoning":5,"cache":{"read":1,"write":2}}}"#;
    let compaction =
        r#"{"modelID":"glm-5-free","providerID":"opencode-go","tokens":{"input":5,"output":5}}"#;
    conn.execute(
        "INSERT INTO session_message VALUES ('a1', 's1', 1, 'assistant', ?1, ?2)",
        (ts, assistant),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_message VALUES ('a2', 's1', 2, 'compaction', ?1, ?2)",
        (ts, compaction),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_message VALUES ('b1', 's2', 1, 'assistant', ?1, ?2)",
        (ts, assistant),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_message VALUES ('b3', 's2', 3, 'assistant', ?1, ?2)",
        (ts, assistant),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_message VALUES ('c1', 's3', 1, 'assistant', ?1, ?2)",
        (ts, assistant),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_message VALUES ('c3', 's3', 3, 'assistant', ?1, ?2)",
        (ts, assistant),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_message VALUES ('c4', 's3', 4, 'assistant', ?1, ?2)",
        (ts, assistant),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_message VALUES ('u1', 's1', 99, 'user', ?1, ?2)",
        (ts, assistant),
    )
    .unwrap();
    drop(conn);

    let rows = scan_db(&db_path).expect("v2 db scans");
    let keys: Vec<&str> = rows.iter().map(|(k, _, _, _)| k.as_str()).collect();
    assert_eq!(keys, ["s1:1", "s1:2", "s2:3", "s3:4"]);
    assert_eq!(rows[0].2, "opencode_go/glm-5");
    assert_eq!(rows[1].2, "opencode_go/glm-5-free");
}

#[test]
fn opencode_go_pricing_prefix_and_free_models_keep_zero_cost() {
    assert_eq!(
        normalize_model_id("glm-5", Some("opencode-go")),
        "opencode_go/glm-5"
    );
    assert_eq!(
        normalize_model_id("opencode_go/glm-5", Some("opencode-go")),
        "opencode_go/glm-5"
    );
    assert_eq!(
        normalize_model_id("claude-sonnet-4", Some("anthropic")),
        "claude-sonnet-4"
    );
    assert!(is_free_model("big-pickle-free"));
    assert!(is_free_model("opencode_go/glm-5-free"));
    assert!(!is_free_model("opencode_go/glm-5"));

    let mut settings = crate::store::default_settings();
    settings.model_prices.push(ModelPrice {
        model: "opencode_go/glm-5".into(),
        input: 1.0,
        output: 2.0,
        cache_read: 0.0,
        cache_write: 0.0,
        tier: None,
        ..ModelPrice::default()
    });
    let entries = vec![
        Entry {
            day: "2025-10-09".into(),
            model: "opencode_go/glm-5".into(),
            tier: "standard".into(),
            tokens: Tokens {
                input: 1_000_000,
                output: 500_000,
                cache_read: 0,
                cache_write: 0,
            },
            reported_cost: None,
            ..Entry::default()
        },
        Entry {
            day: "2025-10-09".into(),
            model: "opencode_go/glm-5-free".into(),
            tier: "standard".into(),
            tokens: Tokens {
                input: 1_000_000,
                output: 500_000,
                cache_read: 0,
                cache_write: 0,
            },
            reported_cost: None,
            ..Entry::default()
        },
    ];
    let report = summarize_entries(
        "opencode",
        Source {
            status: "scanned".into(),
            scanned: 1,
            skipped: 0,
            history_path: None,
        },
        entries.into_iter(),
        &settings,
        None,
    );
    let paid = report
        .models
        .iter()
        .find(|m| m.model == "opencode_go/glm-5")
        .unwrap();
    assert_eq!(paid.estimated_cost, Some(2.0));
    let free = report
        .models
        .iter()
        .find(|m| m.model == "opencode_go/glm-5-free")
        .unwrap();
    assert_eq!(free.estimated_cost, Some(0.0));
    assert_eq!(free.unpriced_tokens, 0);
}

#[test]
fn missing_and_empty_databases_are_handled_without_mutation() {
    let dir = crate::testing::TempDir::new();
    let missing = dir.path().join("opencode.db");
    assert!(scan_db(&missing).is_none());
    assert!(!missing.exists(), "read-only open must never create a DB");

    let empty = dir.path().join("opencode-empty.db");
    let conn = Connection::open(&empty).unwrap();
    drop(conn);
    let rows = scan_db(&empty).expect("empty db succeeds with zero rows");
    assert!(rows.is_empty());
}
