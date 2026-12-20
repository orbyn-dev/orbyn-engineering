//! Paged and streamed usage request queries keep bounded pages and effective semantics.

use rusqlite::params;

use super::fixture;
use crate::Store;

fn insert_request(
    store: &Store,
    key: &str,
    semantics: &str,
    replaces: Option<&str>,
    session: Option<&str>,
    total: Option<i64>,
) {
    store
        .writer()
        .execute(
            "INSERT INTO usage_requests
             (request_key, workspace, account, harness, session, attempt, sequence, at, day,
              evidence, semantics, replaces_key, input_tokens, total_tokens, created_at)
             VALUES (?1, NULL, 'codex', 'codex', ?2, 0, 0, '2026-12-10T01:00:00Z',
                     '2026-12-10', 'stream_final', ?3, ?4, ?5, ?5, '2026-12-10T01:00:00Z')",
            params![key, session, semantics, replaces, total],
        )
        .unwrap();
}

fn insert_many(store: &Store, count: usize) {
    let mut conn = store.writer();
    let tx = conn.transaction().unwrap();
    for index in 0..count {
        tx.execute(
            "INSERT INTO usage_requests
             (request_key, workspace, account, harness, session, attempt, sequence, at, day,
              evidence, semantics, replaces_key, input_tokens, total_tokens, created_at)
             VALUES (?1, NULL, 'codex', 'codex', NULL, 0, 0, '2026-12-10T01:00:00Z',
                     '2026-12-10', 'stream_final', 'increment', NULL, 10, 10, '2026-12-10T01:00:00Z')",
            params![format!("base-{index}")],
        )
        .unwrap();
    }
    tx.commit().unwrap();
}

#[test]
fn paged_and_streamed_readers_match_the_expected_order() {
    let f = fixture();
    insert_many(&f.store, 300);
    let first = f.store.usage_requests_page(None, None, 100).unwrap();
    assert_eq!(first.len(), 100);
    let second = f
        .store
        .usage_requests_page(None, first.last().map(|row| row.id), 100)
        .unwrap();
    assert_eq!(second.len(), 100);
    assert!(second[0].id > first[99].id);
    let streamed_rows: Vec<String> = f
        .store
        .usage_requests_iter(None)
        .map(|row| row.unwrap().request_key)
        .collect();
    let expected: Vec<String> = (0..300).map(|index| format!("base-{index}")).collect();
    assert_eq!(
        streamed_rows, expected,
        "streamed rows match the inserted keys"
    );
    let streamed: Vec<i64> = f
        .store
        .usage_requests_iter(None)
        .map(|row| row.unwrap().id)
        .collect();
    assert_eq!(streamed.len(), 300);
    assert!(streamed.windows(2).all(|pair| pair[0] < pair[1]));
    let full = f.store.usage_requests_since(None).unwrap();
    assert_eq!(streamed, full.iter().map(|row| row.id).collect::<Vec<_>>());
}

#[test]
fn effective_stream_resolves_replacements_and_cumulative_rows_across_pages() {
    let f = fixture();
    // The earlier cumulative snapshot sits on the first page; the winning snapshot and
    // replacement row sit past the page boundary.
    insert_request(&f.store, "c0", "cumulative", None, Some("s1"), Some(100));
    insert_many(&f.store, 270);
    insert_request(&f.store, "c1", "cumulative", None, Some("s1"), Some(150));
    insert_request(
        &f.store,
        "fix",
        "replacement",
        Some("base-0"),
        None,
        Some(15),
    );
    let streamed: Vec<String> = f
        .store
        .effective_usage_requests_iter(None)
        .map(|row| row.unwrap().request_key)
        .collect();
    let full = f.store.effective_usage_requests(None).unwrap();
    assert_eq!(
        streamed,
        full.iter()
            .map(|row| row.request_key.clone())
            .collect::<Vec<_>>()
    );
    let mut expected: Vec<String> = (1..270).map(|index| format!("base-{index}")).collect();
    expected.push("c1".to_owned());
    expected.push("fix".to_owned());
    assert_eq!(streamed, expected, "effective rows match the resolved keys");
    assert_eq!(
        full.iter()
            .map(|row| row.request_key.clone())
            .collect::<Vec<_>>(),
        expected
    );
    assert!(
        !streamed.contains(&"c0".to_owned()),
        "older snapshot is dropped"
    );
    assert!(
        !streamed.contains(&"base-0".to_owned()),
        "replaced row is dropped"
    );
    assert!(streamed.contains(&"c1".to_owned()));
    assert!(streamed.contains(&"fix".to_owned()));
    assert_eq!(streamed.len(), 271);

    // Paging by hand yields the same rows in the same order.
    let mut paged = Vec::new();
    let mut after = None;
    loop {
        let page = f
            .store
            .effective_usage_requests_page(None, after, 37)
            .unwrap();
        if page.is_empty() {
            break;
        }
        after = page.last().map(|row| row.id);
        paged.extend(page.into_iter().map(|row| row.request_key));
        if paged.len() >= 271 {
            break;
        }
    }
    assert_eq!(paged, expected);
}

#[test]
fn effective_page_uses_index_for_the_full_cumulative_group() {
    let f = fixture();
    let conn = f.store.reader();
    let sql = crate::runs::usage_query::effective_page_sql();
    let plan: Vec<String> = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap()
        .query_map(
            params![Option::<&str>::None, Option::<i64>::None, 10i64],
            |row| row.get::<_, String>(3),
        )
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let plan = plan.join("\n");
    assert!(plan.contains("usage_requests_cumulative"), "{plan}");
    assert!(plan.contains("usage_requests_by_run (run=?)"), "{plan}");
    assert!(
        plan.contains("<expr>=") && plan.contains("attempt=?") && plan.contains("operation=?"),
        "{plan}"
    );
}

#[test]
fn effective_stream_holds_one_snapshot_across_pages_and_writes() {
    let f = fixture();
    insert_many(&f.store, 300);
    insert_request(&f.store, "c0", "cumulative", None, Some("s1"), Some(100));
    let mut expected: Vec<String> = (0..300).map(|index| format!("base-{index}")).collect();
    expected.push("c0".to_owned());
    assert_eq!(
        f.store
            .effective_usage_requests(None)
            .unwrap()
            .iter()
            .map(|row| row.request_key.clone())
            .collect::<Vec<_>>(),
        expected
    );

    let store = &f.store;
    let mut stream = store.effective_usage_requests_iter(None);
    let mut got = Vec::new();
    for _ in 0..10 {
        got.push(stream.next().unwrap().unwrap().request_key);
    }
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut conn = store.writer();
            let tx = conn.transaction().unwrap();
            for (key, session, semantics, replaces, total) in [
                ("fix", None, "replacement", Some("base-0"), Some(15i64)),
                ("c1", Some("s1"), "cumulative", None, Some(200i64)),
                ("late", None, "increment", None, Some(10i64)),
            ] {
                tx.execute(
                    "INSERT INTO usage_requests
                     (request_key, workspace, account, harness, session, attempt, sequence, at,
                      day, evidence, semantics, replaces_key, input_tokens, total_tokens, created_at)
                     VALUES (?1, NULL, 'codex', 'codex', ?2, 0, 0, '2026-12-10T01:00:00Z',
                             '2026-12-10', 'stream_final', ?3, ?4, ?5, ?5, '2026-12-10T01:00:00Z')",
                    params![key, session, semantics, replaces, total],
                )
                .unwrap();
            }
            tx.execute(
                "DELETE FROM usage_requests WHERE request_key = 'base-260'",
                [],
            )
            .unwrap();
            tx.commit().unwrap();
        });
    });
    for row in stream.by_ref() {
        got.push(row.unwrap().request_key);
    }
    drop(stream);
    assert_eq!(
        got, expected,
        "the iterator keeps its opening snapshot across pages"
    );

    let after: Vec<String> = store
        .effective_usage_requests(None)
        .unwrap()
        .into_iter()
        .map(|row| row.request_key)
        .collect();
    assert!(after.contains(&"fix".to_owned()));
    assert!(after.contains(&"c1".to_owned()));
    assert!(after.contains(&"late".to_owned()));
    assert!(!after.contains(&"base-0".to_owned()));
    assert!(!after.contains(&"c0".to_owned()));
    assert!(!after.contains(&"base-260".to_owned()));
}

#[test]
fn four_concurrent_streams_with_nested_reads_complete() {
    let f = fixture();
    insert_many(&f.store, 300);
    let store = &f.store;
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(move || {
                let mut count = 0;
                for row in store.effective_usage_requests_iter(None) {
                    let row = row.unwrap();
                    let nested = store.usage_request(&row.request_key).unwrap().unwrap();
                    assert_eq!(nested.id, row.id);
                    count += 1;
                }
                assert_eq!(count, 300);
            });
        }
    });
}

#[test]
fn stream_and_reset_in_place_complete_with_nested_reads() {
    let f = fixture();
    insert_many(&f.store, 300);
    let store = &f.store;
    let path = f.path.clone();
    let mut stream = store.effective_usage_requests_iter(None);
    assert!(stream.next().unwrap().is_ok());
    let (reset_tx, reset_rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            store.reset_in_place(&path).unwrap();
            let _ = reset_tx.send(());
        });
        std::thread::yield_now();
        assert!(
            reset_rx
                .recv_timeout(std::time::Duration::from_millis(50))
                .is_err()
        );
        for row in stream.by_ref() {
            let row = row.unwrap();
            assert!(store.usage_request(&row.request_key).unwrap().is_some());
        }
        drop(stream);
        assert!(
            reset_rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .is_ok()
        );
    });
}
