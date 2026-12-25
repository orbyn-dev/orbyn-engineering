//! Statement budgets for the actual thread list, family and pull-link queries.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rusqlite::trace::{TraceEvent, TraceEventCodes};

use super::perf_budgets::seed_perf_db;
use crate::Store;
use crate::testing::TempDir;

#[test]
fn hydrated_thread_lists_stay_within_two_statements() {
    for n in [50, 500] {
        let dir = TempDir::new();
        let path = dir.path().join("store.sqlite");
        seed_perf_db(&path, n, 0, 0, 0, 0);
        let store = Store::open(&path, "epoch").unwrap();
        store.writer().execute_batch(
            "UPDATE threads SET parent_thread_id = 't-000000' WHERE id != 't-000000';
             INSERT INTO thread_pull_requests
               SELECT id, project_id, 1, 'url', 'title', 'open', 'head', 'base', NULL FROM threads;
             INSERT INTO profile_applications VALUES ('thread','t-000000','profile','name',5,1,'{}','now');
             INSERT INTO issue_watches(thread_id,tracker,scope,issue_key,created_at)
               VALUES('t-000000','tracker','scope','key','now');
             UPDATE runs SET chief_silent_handoff = 1 WHERE id = 'r-active';"
        ).unwrap();
        let expected = store.thread("t-000000").unwrap();
        assert!(expected.active_run.is_some());
        let count = Arc::new(AtomicUsize::new(0));
        store.read.exclusive(|readers| {
            for reader in readers {
                let counter = Arc::clone(&count);
                reader
                    .trace_v2(
                        TraceEventCodes::SQLITE_TRACE_STMT,
                        Some(move |_: TraceEvent<'_>| {
                            counter.fetch_add(1, Ordering::Relaxed);
                        }),
                    )
                    .unwrap();
            }
        });
        let check = |rows: Vec<orbyn_contracts::Thread>| {
            let calls = count.swap(0, Ordering::Relaxed);
            assert!((1..=2).contains(&calls), "{calls} statements at N={n}");
            assert_eq!(rows.len(), n);
            let first = rows.iter().find(|t| t.id == expected.id).unwrap();
            assert_eq!(
                serde_json::to_value(first).unwrap(),
                serde_json::to_value(&expected).unwrap()
            );
        };
        check(store.list_threads(None, false).unwrap());
        check(store.list_threads(Some("p-perf"), false).unwrap());
        check(store.thread_family("t-000001").unwrap().threads);
        check(store.threads_linked_to_pull("p-perf", 1).unwrap());
    }
}

#[test]
fn explorer_keeps_shared_session_candidates_and_skips_idle_outsiders() {
    let f = super::fixture();
    let store = &f.store;
    let project = store.thread(&f.thread).unwrap().project_id;
    let active = super::thread_in(store, &project);
    let console = super::thread_in(store, &project);
    super::admit(store, &active).unwrap();
    let rows = store
        .explorer_threads("other", std::slice::from_ref(&console))
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .any(|t| t.id == active && t.active_run.is_some())
    );
    assert!(rows.iter().any(|t| t.id == console));
    assert_eq!(store.explorer_threads(&project, &[]).unwrap().len(), 3);
    assert!(!store.project_has_threads("other").unwrap());
    store
        .writer()
        .execute("UPDATE threads SET archived_at = 'then'", [])
        .unwrap();
    assert!(store.project_has_threads(&project).unwrap());
    assert!(
        store
            .explorer_threads(&project, &[console])
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.list_threads(Some(&project), true).unwrap().len(), 3);
}

#[test]
fn family_distinguishes_missing_threads_from_cycles() {
    let f = super::fixture();
    assert!(matches!(
        f.store.thread_family("missing"),
        Err(crate::CoreError::NotFound(_))
    ));
    f.store
        .writer()
        .execute("UPDATE threads SET parent_thread_id = id", [])
        .unwrap();
    assert!(matches!(
        f.store.thread_family(&f.thread),
        Err(crate::CoreError::Invalid(_))
    ));
}

#[test]
fn permission_recheck_sees_a_lowered_mode_even_with_a_previous_snapshot() {
    use orbyn_contracts::{PermissionMode, UpdateThread};
    let f = super::fixture();
    let set = |mode| {
        f.store
            .update_thread(
                &f.thread,
                &UpdateThread {
                    permission_mode: Some(mode),
                    ..Default::default()
                },
                "user",
            )
            .unwrap()
    };
    let previous = set(PermissionMode::Auto);
    set(PermissionMode::Supervised);
    let wanted = previous.lifecycle.unwrap().permission_mode;
    let current = f.store.thread_permission_mode(&f.thread).unwrap();
    assert!(wanted.looser_than(current));
    assert!(matches!(
        f.store.thread_permission_mode("missing"),
        Err(crate::CoreError::NotFound(_))
    ));
}
