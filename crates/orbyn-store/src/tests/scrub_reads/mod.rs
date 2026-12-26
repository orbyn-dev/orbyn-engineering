//! Verify statement budgets with real SQLite traces, including a second chunk.
use std::sync::atomic::Ordering;

use super::perf_budgets::seed_perf_db;
use crate::Store;
use crate::testing::TempDir;

fn board(n: usize) -> (TempDir, Store, Vec<String>) {
    let dir = TempDir::new();
    let path = dir.path().join("store.sqlite");
    seed_perf_db(&path, 2, n, 0, 0, 0);
    let store = Store::open(&path, "epoch").unwrap();
    let ids = store
        .crew_work_tasks("crew-perf", 1000)
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), n);
    (dir, store, ids)
}

#[test]
fn crew_redaction_reads_scale_by_chunks() {
    let (_dir, store, ids) = board(501);
    let calls = store.trace_reader_queries_for_test();
    let scrub_ids = store.crew_scrub_task_ids("crew-perf").unwrap();
    assert_eq!(scrub_ids.len(), ids.len());
    assert_eq!(calls.swap(0, Ordering::Relaxed), 1);
    for n in [50, 500, 501] {
        for chunk in scrub_ids[..n].chunks(crate::SQL_IN_CHUNK) {
            assert!(store.crew_answer_keys_of_tasks(chunk).unwrap().is_empty());
            assert!(store.crew_repros_of_tasks(chunk).unwrap().is_empty());
        }
        assert_eq!(
            calls.swap(0, Ordering::Relaxed),
            2 * n.div_ceil(crate::SQL_IN_CHUNK)
        );
    }
}
