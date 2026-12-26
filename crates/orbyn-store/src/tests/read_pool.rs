//! Bounded read pool: parallel readers, bounded waiting and in-place reset.

use std::sync::{Barrier, mpsc};
use std::time::Duration;

use super::fixture;
use crate::db::read_pool::{INITIAL_READ_POOL_SIZE, READ_POOL_SIZE};

#[test]
fn concurrent_readers_hold_distinct_connections() {
    let f = fixture();
    let store = &f.store;
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let barrier = &barrier;
            scope.spawn(move || {
                let conn = store.reader();
                // A single shared Mutex<Connection> would deadlock here: the first
                // reader holds its guard until the second reaches the barrier.
                barrier.wait();
                let one: i64 = conn.query_row("SELECT 1", [], |row| row.get(0)).unwrap();
                assert_eq!(one, 1);
            });
        }
    });
}

#[test]
fn pool_is_bounded_and_releases_waiting_readers() {
    let f = fixture();
    let store = &f.store;
    let (tx, rx) = mpsc::channel();
    let guards: Vec<_> = (0..READ_POOL_SIZE).map(|_| store.reader()).collect();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let _guard = store.reader();
            let _ = tx.send(());
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "a reader beyond the pool bound waits while every connection is checked out"
        );
        drop(guards);
        assert!(
            rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "releasing a pooled connection unblocks the waiting reader"
        );
    });
}

#[test]
fn concurrent_reset_and_waiting_readers_do_not_deadlock() {
    for _ in 0..6 {
        let f = fixture();
        let store = &f.store;
        let path = f.path.clone();
        let guards: Vec<_> = (0..READ_POOL_SIZE).map(|_| store.reader()).collect();
        let (waiting_tx, waiting_rx) = mpsc::channel();
        let (reset_tx, reset_rx) = mpsc::channel();
        std::thread::scope(|scope| {
            for index in 0..2 {
                let waiting_tx = waiting_tx.clone();
                scope.spawn(move || {
                    let guard = store.reader();
                    let _ = waiting_tx.send(index);
                    drop(guard);
                });
            }
            let path = path.clone();
            scope.spawn(move || {
                store.reset_in_place(&path).unwrap();
                let _ = reset_tx.send(());
            });
            // Let the reset and readers queue while every connection is checked out.
            std::thread::yield_now();
            drop(guards);
            for _ in 0..2 {
                assert!(
                    waiting_rx.recv_timeout(Duration::from_secs(30)).is_ok(),
                    "a waiting reader must wake after a concurrent reset"
                );
            }
            assert!(
                reset_rx.recv_timeout(Duration::from_secs(30)).is_ok(),
                "reset_in_place must finish while readers wait"
            );
        });
    }
}

#[test]
fn reset_in_place_swaps_the_pool_and_reopens_empty() {
    let f = fixture();
    let count = |sql: &str| -> i64 {
        let conn = f.store.reader();
        conn.query_row(sql, [], |row| row.get(0)).unwrap()
    };
    assert_eq!(count("SELECT COUNT(*) FROM projects"), 1);
    f.store.reset_in_place(&f.path).unwrap();
    assert_eq!(count("SELECT COUNT(*) FROM projects"), 0);
    f.store.quick_health_check().unwrap();
    let reopened = crate::Store::open(&f.path, "epoch-after-reset").unwrap();
    let projects: i64 = reopened
        .reader()
        .query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))
        .unwrap();
    assert_eq!(projects, 0);
}

#[test]
fn snapshot_connection_enforces_query_only() {
    let f = fixture();
    let snap = f.store.read.snapshot_connection().unwrap();
    let q_only: i64 = snap
        .query_row("PRAGMA query_only", [], |r| r.get(0))
        .unwrap();
    assert_eq!(q_only, 1);
    assert!(
        snap.execute("CREATE TABLE blocked_write (id INTEGER)", [])
            .is_err()
    );
    assert!(
        snap.execute("INSERT INTO settings (key, value) VALUES ('k', 'v')", [])
            .is_err()
    );
    drop(snap);
    f.store.read.release_snapshot();
}

#[test]
fn lazy_pool_scales_from_initial_to_max_and_resets_cleanly() {
    let f = fixture();
    assert_eq!((INITIAL_READ_POOL_SIZE, READ_POOL_SIZE), (2, 8));
    assert_eq!(f.store.read.live_count(), INITIAL_READ_POOL_SIZE);

    let guards: Vec<_> = (0..READ_POOL_SIZE).map(|_| f.store.reader()).collect();
    assert_eq!(f.store.read.live_count(), READ_POOL_SIZE);
    for guard in &guards {
        assert_eq!(
            guard
                .query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    drop(guards);

    f.store.reset_in_place(&f.path).unwrap();
    assert_eq!(f.store.read.live_count(), INITIAL_READ_POOL_SIZE);
    let post_reset: Vec<_> = (0..READ_POOL_SIZE).map(|_| f.store.reader()).collect();
    assert_eq!(post_reset.len(), READ_POOL_SIZE);
    assert_eq!(f.store.read.live_count(), READ_POOL_SIZE);
}

#[test]
fn pooled_readers_reject_writes_before_and_after_reset() {
    let f = fixture();
    for reset in [false, true] {
        if reset {
            f.store.reset_in_place(&f.path).unwrap();
        }
        // Keep all guards alive to exercise both pre-opened and lazy connections.
        let readers: Vec<_> = (0..READ_POOL_SIZE).map(|_| f.store.reader()).collect();
        for reader in readers {
            let error = reader
                .execute("CREATE TABLE blocked_write (id INTEGER)", [])
                .unwrap_err();
            assert_eq!(
                error.sqlite_error_code(),
                Some(rusqlite::ErrorCode::ReadOnly)
            );
        }
    }
}

#[test]
fn failed_reset_keeps_fallback_readers_query_only() {
    let f = fixture();
    // A directory cannot be unlinked as a database or reopened as a SQLite file.
    let blocked = f.path.with_extension("blocked");
    std::fs::create_dir(&blocked).unwrap();
    assert!(f.store.reset_in_place(&blocked).is_err());
    let readers: Vec<_> = (0..INITIAL_READ_POOL_SIZE)
        .map(|_| f.store.reader())
        .collect();
    for reader in readers {
        let err = reader
            .execute_batch("CREATE TABLE blocked_write (id INTEGER)")
            .unwrap_err();
        assert_eq!(err.sqlite_error_code(), Some(rusqlite::ErrorCode::ReadOnly));
    }
}
