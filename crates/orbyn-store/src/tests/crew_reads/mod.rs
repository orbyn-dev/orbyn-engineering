//! Verify statement budgets with real SQLite traces, including a second chunk.
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rusqlite::trace::{TraceEvent, TraceEventCodes};

use super::perf_budgets::seed_perf_db;
use crate::testing::TempDir;
use crate::{CrewRead, Store};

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

fn trace(store: &Store) -> Arc<AtomicUsize> {
    let calls = Arc::new(AtomicUsize::new(0));
    store.read.exclusive(|readers| {
        for reader in readers {
            let count = Arc::clone(&calls);
            reader
                .trace_v2(
                    TraceEventCodes::SQLITE_TRACE_STMT,
                    Some(move |event: TraceEvent<'_>| {
                        if let TraceEvent::Stmt(_, sql) = event
                            && (sql.starts_with("SELECT") || sql.starts_with("WITH"))
                        {
                            count.fetch_add(1, Ordering::Relaxed);
                        }
                    }),
                )
                .unwrap();
        }
    });
    calls
}

#[test]
fn crew_projection_reads_scale_by_chunks() {
    let (_dir, store, ids) = board(501);
    store.park_manual_check(&ids[0], "chk-manual", 100).unwrap();
    let calls = trace(&store);
    for n in [50, 500, 501] {
        for (view, budget) in [
            (CrewRead::Board, 5),
            (CrewRead::List, 10),
            (CrewRead::Map, 3),
            (CrewRead::NeedsYou, 4),
            (CrewRead::Review, 8),
            (CrewRead::Results, 1),
            (CrewRead::Refusals, 1),
        ] {
            let rows = store
                .crew_flow_batch(ids[..n].iter().map(String::as_str), view)
                .unwrap();
            let count = calls.swap(0, Ordering::Relaxed);
            assert_eq!(
                count,
                budget * n.div_ceil(500),
                "statement count for {n} tasks"
            );
            if view == CrewRead::NeedsYou {
                assert!(rows.get(&ids[0]).unwrap().manual_waiting);
                assert!(!rows.get(&ids[1]).unwrap().manual_waiting);
            }
            if matches!(view, CrewRead::Board | CrewRead::List | CrewRead::Map) {
                for id in &ids[..n] {
                    let data = rows.get(id).unwrap();
                    assert_eq!(data.run.as_ref().unwrap().task_id, *id);
                    if view == CrewRead::List {
                        assert_eq!(data.task.as_ref().unwrap().id, *id);
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "local board hydration benchmark, run explicitly with --ignored --nocapture"]
fn compare_board_reads_on_500_tasks() {
    let (_dir, store, ids) = board(500);
    let legacy = || {
        // Reproduce the old board's store reads on this no-fix, no-review fixture,
        // including each task's redaction inputs before the card loads.
        for id in &ids {
            assert!(store.crew_run(id).unwrap().is_some());
            assert!(store.crew_answer_key(id).unwrap().is_none());
            assert!(store.crew_repros_of(id).unwrap().is_empty());
        }
        for id in &ids {
            assert!(store.crew_fixes_of(id).unwrap().is_empty());
            for _ in 0..2 {
                assert!(store.crew_evidence(id).unwrap().is_empty());
                assert!(store.crew_brief(id).unwrap().is_none());
                assert!(store.crew_gates(id).unwrap().is_empty());
            }
            let run = store.crew_run(id).unwrap().unwrap();
            assert!(store.background_run(&run.lead_thread_id).unwrap().is_none());
            assert!(store.crew_route_decisions(id).unwrap().is_empty());
            assert!(store.merge_entry(id).unwrap().is_none());
            assert!(store.crew_merge(id).unwrap().is_none());
        }
    };
    let batched = || {
        let scrub_ids = store.crew_scrub_task_ids("crew-perf").unwrap();
        assert_eq!(scrub_ids.len(), ids.len());
        assert!(
            store
                .crew_answer_keys_of_tasks(&scrub_ids)
                .unwrap()
                .is_empty()
        );
        assert!(store.crew_repros_of_tasks(&scrub_ids).unwrap().is_empty());
        let batch = store
            .crew_flow_batch(ids.iter().map(String::as_str), CrewRead::Board)
            .unwrap();
        for id in &ids {
            let data = batch.get(id).unwrap();
            assert!(data.run.is_some() && !data.background && data.fixes.is_empty());
            assert!(data.brief.is_none() && data.gates.is_empty() && data.evidence.is_empty());
            assert!(data.routes.is_empty() && data.record.is_none() && data.entry.is_none());
        }
    };
    let median = |load: &dyn Fn()| -> Duration {
        load();
        let mut times = [(); 9].map(|_| {
            let start = Instant::now();
            load();
            start.elapsed()
        });
        times.sort();
        times[4]
    };
    let (before, after) = (median(&legacy), median(&batched));
    eprintln!(
        "500 task board reads, median of 9: {before:?} -> {after:?} ({:.1}x)",
        before.as_secs_f64() / after.as_secs_f64()
    );
}

#[test]
fn deliveries_history_and_plan_search_stay_bounded() {
    let dir = TempDir::new();
    let path = dir.path().join("store.sqlite");
    seed_perf_db(&path, 80, 1, 0, 0, 0);
    let store = Store::open(&path, "epoch").unwrap();
    store
        .writer()
        .execute_batch(
            "INSERT INTO scheduled_tasks (id, task) VALUES ('schedule','{}');
         INSERT INTO task_runs (id,task_id,source,started_at,started_unix,status,queued_id)
           SELECT id,'schedule','manual',created_at,rowid,'started',id FROM threads ORDER BY id LIMIT 50;
         INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, ended_at, queued_message_id)
           VALUES ('run-linked','t-000001','fake','completed','epoch','t','t','t-000001');
         INSERT INTO crew_messages (id,task_id,sender,recipient,kind,body)
           SELECT 'sha256:'||id,'sha256:task-000000',id,'lead','question','{}' FROM threads;
         INSERT INTO crew_deliveries (message_id,recipient,thread_id,mode,at)
           SELECT id,'lead','lead-thread','live','t' FROM crew_messages;",
        )
        .unwrap();
    let calls = trace(&store);
    let edges = store.crew_message_edges("crew-perf", 80, 100).unwrap().0;
    assert_eq!(calls.swap(0, Ordering::Relaxed), 2);
    assert_eq!(edges.len(), 80);
    assert!(
        edges
            .iter()
            .all(|e| e.mode.as_deref() == Some("live") && e.recipients == 1)
    );
    let (labels, total) = store
        .crew_message_labels("crew-perf", None, 10, 30)
        .unwrap();
    assert_eq!(calls.swap(0, Ordering::Relaxed), 2);
    assert_eq!((labels.len(), total), (10, 80));
    assert_eq!(labels[0].sender, edges[30].sender);
    let runs = store.task_runs("schedule").unwrap();
    assert_eq!(calls.swap(0, Ordering::Relaxed), 1);
    assert_eq!(runs.len(), 50);
    assert_eq!(runs.iter().filter(|r| r.outcome == "completed").count(), 1);
    assert_eq!(runs.iter().filter(|r| r.outcome == "cancelled").count(), 49);
    let found = store
        .search_plan_steps(
            "p-perf",
            &orbyn_contracts::SessionPlanStepSearch {
                query: "needle".into(),
                selection: None,
            },
        )
        .unwrap();
    assert_eq!(calls.swap(0, Ordering::Relaxed), 3);
    assert!(found.partial && found.matches.is_empty());
}
