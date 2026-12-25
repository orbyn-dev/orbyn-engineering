//! Bounded usage request retention on record, on open and on explicit prune.

use rusqlite::params;

use super::fixture;
use crate::util::now;
use crate::{NewUsageRequest, Store};

const OLD: &str = "2000-01-01T00:00:00Z";

fn insert_row(store: &Store, key: &str, created_at: &str) {
    store
        .writer()
        .execute(
            "INSERT INTO usage_requests
             (request_key, account, harness, at, day, evidence, created_at)
             VALUES (?1, 'acct', 'claude', '2026-12-10T01:00:00Z', '2026-12-10', 'provider_response', ?2)",
            params![key, created_at],
        )
        .unwrap();
}

fn keys(store: &Store) -> Vec<String> {
    let conn = store.reader();
    let mut statement = conn
        .prepare("SELECT request_key FROM usage_requests ORDER BY id")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn prune_removes_expired_rows_and_keeps_recent_ones() {
    let f = fixture();
    insert_row(&f.store, "old", OLD);
    insert_row(&f.store, "recent", &now());
    assert_eq!(f.store.prune_usage_requests(&now()).unwrap(), 1);
    assert_eq!(keys(&f.store), ["recent"]);
}

#[test]
fn startup_prunes_expired_usage_requests() {
    let f = fixture();
    insert_row(&f.store, "old", OLD);
    insert_row(&f.store, "recent", &now());
    let path = f.path.clone();
    drop(f.store);
    let reopened = Store::open(&path, "epoch-b").unwrap();
    assert_eq!(keys(&reopened), ["recent"]);
}

#[test]
fn startup_prune_removes_only_one_bounded_batch_per_open() {
    let f = fixture();
    let total = crate::runs::usage_retention::STARTUP_PRUNE_LIMIT + 7;
    {
        let mut conn = f.store.writer();
        let tx = conn.transaction().unwrap();
        for index in 0..total {
            tx.execute(
                "INSERT INTO usage_requests
                 (request_key, account, harness, at, day, evidence, created_at)
                 VALUES (?1, 'acct', 'claude', '2026-12-10T01:00:00Z',
                         '2026-12-10', 'provider_response', ?2)",
                params![format!("old-{index}"), OLD],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let path = f.path.clone();
    drop(f.store);
    let reopened = Store::open(&path, "epoch-b").unwrap();
    let left: i64 = reopened
        .reader()
        .query_row("SELECT COUNT(*) FROM usage_requests", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 7, "one open removes only the bounded startup batch");
    drop(reopened);
    let drained = Store::open(&path, "epoch-c").unwrap();
    let left: i64 = drained
        .reader()
        .query_row("SELECT COUNT(*) FROM usage_requests", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0, "the next open removes the remaining expired rows");
}

#[test]
fn explicit_prune_enforces_the_row_cap() {
    let f = fixture();
    for index in 0..5 {
        insert_row(&f.store, &format!("k{index}"), &now());
    }
    let mut conn = f.store.writer();
    let tx = conn.transaction().unwrap();
    let removed = crate::runs::usage_retention::prune_usage_requests_tx(&tx, OLD, 3).unwrap();
    tx.commit().unwrap();
    drop(conn);
    assert_eq!(removed, 2);
    assert_eq!(keys(&f.store), ["k2", "k3", "k4"]);
}

#[test]
fn startup_prune_trims_over_cap_backlog_in_bounded_batches() {
    let f = fixture();
    let created = now();
    let total = 605;
    {
        let mut conn = f.store.writer();
        let tx = conn.transaction().unwrap();
        for index in 0..total {
            tx.execute(
                "INSERT INTO usage_requests
                 (request_key, account, harness, at, day, evidence, created_at)
                 VALUES (?1, 'acct', 'claude', '2026-12-10T01:00:00Z',
                         '2026-12-10', 'provider_response', ?2)",
                params![format!("k{index}"), created],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let prune = |max_rows: i64| -> usize {
        let mut conn = f.store.writer();
        let tx = conn.transaction().unwrap();
        let removed =
            crate::runs::usage_retention::prune_usage_requests_startup(&tx, OLD, max_rows).unwrap();
        tx.commit().unwrap();
        drop(conn);
        removed
    };
    assert_eq!(prune(5), 512, "one open removes one bounded capped batch");
    let left: i64 = f
        .store
        .reader()
        .query_row("SELECT COUNT(*) FROM usage_requests", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 93);
    assert_eq!(
        prune(5),
        93 - 5,
        "the next open removes the remaining excess"
    );
    assert_eq!(
        keys(&f.store),
        ["k600", "k601", "k602", "k603", "k604"],
        "the newest max_rows survive repeated bounded pruning"
    );
}

#[test]
fn recording_a_request_prunes_expired_rows_in_the_same_transaction() {
    let f = fixture();
    insert_row(&f.store, "old", OLD);
    let recorded = f
        .store
        .record_usage_request(&NewUsageRequest {
            request_key: "new".into(),
            account: "acct".into(),
            harness: "claude".into(),
            day: "2026-12-10".into(),
            at: "2026-12-10T01:00:00Z".into(),
            evidence: "provider_response".into(),
            input_tokens: Some(10),
            total_tokens: Some(10),
            ..NewUsageRequest::default()
        })
        .unwrap();
    assert!(recorded);
    assert_eq!(keys(&f.store), ["new"]);
}

#[test]
fn prune_rejects_invalid_timestamp() {
    let f = fixture();
    let err = f
        .store
        .prune_usage_requests("not-a-timestamp")
        .expect_err("non-RFC3339 timestamp must fail");
    assert!(
        matches!(err, crate::error::CoreError::Invalid(_)),
        "expected CoreError::Invalid, got {err:?}"
    );
}

#[test]
fn startup_prune_handles_expired_and_over_cap_recent_rows_together() {
    let f = fixture();
    let recent = now();
    let max_rows = crate::runs::usage_retention::MAX_USAGE_REQUEST_ROWS;
    let extra_recent = 4;
    let expired_count = 3;
    {
        let mut conn = f.store.writer();
        let tx = conn.transaction().unwrap();
        let mut insert = tx
            .prepare(
                "INSERT INTO usage_requests
                 (request_key, account, harness, at, day, evidence, created_at)
                 VALUES (?1, 'acct', 'claude', '2026-12-10T01:00:00Z',
                         '2026-12-10', 'provider_response', ?2)",
            )
            .unwrap();
        for index in 0..expired_count {
            insert
                .execute(params![format!("old-{index}"), OLD])
                .unwrap();
        }
        for index in 0..(max_rows + extra_recent) {
            insert
                .execute(params![format!("recent-{index}"), recent])
                .unwrap();
        }
        drop(insert);
        tx.commit().unwrap();
    }
    let path = f.path.clone();
    drop(f.store);

    let reopened = Store::open(&path, "epoch-b").unwrap();
    let conn = reopened.reader();
    let remaining: i64 = conn
        .query_row("SELECT COUNT(*) FROM usage_requests", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        remaining, max_rows,
        "startup prunes both expired rows and over-cap recent rows"
    );
    let remaining_expired: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM usage_requests WHERE created_at = ?1",
            [OLD],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining_expired, 0);
    let oldest_surviving: String = conn
        .query_row(
            "SELECT request_key FROM usage_requests ORDER BY id ASC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(oldest_surviving, format!("recent-{extra_recent}"));
}
