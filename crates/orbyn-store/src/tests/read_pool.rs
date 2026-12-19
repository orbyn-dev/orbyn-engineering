//! Bounded read pool: parallel readers, bounded waiting and in-place reset.

use std::sync::{Barrier, mpsc};
use std::time::Duration;

use super::fixture;
use crate::db::read_pool::READ_POOL_SIZE;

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
