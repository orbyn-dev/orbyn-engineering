//! Count the actual Flow API reads, including the crew-wide scrub and Needs You field.
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use orbyn_contracts::FlowColumnId;
use rusqlite::trace::{TraceEvent, TraceEventCodes};

use super::support::page;
use crate::crew::tests::review::support::{arc, crew};
use crate::crew::tests::support::harness::{Turn, World};

fn seed(w: &World, start: usize, end: usize) {
    let mut writer = w.core.store.writer_for_test();
    let tx = writer.transaction().unwrap();
    let states = ["needs_person", "passed", "failed", "running", "briefed"];
    for i in start..end {
        let id = format!("sha256:{i:064x}");
        tx.execute(
            "INSERT INTO crew_tasks (id,crew_id,run_id,state,created_at,updated_at)
             VALUES (?1,?2,?3,?4,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            (&id, &w.lead, format!("run-{i}"), states[i % states.len()]),
        )
        .unwrap();
        tx.execute(
            "INSERT INTO crew_runs (task_id,lead_thread_id,member,attempts) VALUES (?1,?2,?3,1)",
            (&id, &w.lead, format!("worker-{i}")),
        )
        .unwrap();
    }
    tx.commit().unwrap();
}

#[tokio::test]
async fn flow_sources_keep_fixed_read_counts_and_stable_order() {
    let w = crew(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    // Isolate task scaling from the one-time engine registry discovery on the first map.
    w.core.engines.statuses(false).await.unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    // Keep the eager readers checked out together so both are traced.
    for mut reader in [w.core.store.reader(), w.core.store.reader()] {
        let counter = Arc::clone(&count);
        reader
            .trace_v2(
                TraceEventCodes::SQLITE_TRACE_STMT,
                Some(move |event: TraceEvent<'_>| {
                    if let TraceEvent::Stmt(_, sql) = event
                        && (sql.trim_start().starts_with("SELECT")
                            || sql.trim_start().starts_with("WITH"))
                    {
                        counter.fetch_add(1, Ordering::Relaxed);
                    }
                }),
            )
            .unwrap();
    }
    let reads = || count.swap(0, Ordering::Relaxed);
    let mut previous = None;
    for (start, n) in [(0, 50), (50, 500)] {
        seed(&w, start, n);
        reads();
        let board = w
            .core
            .crew_flow_board(&w.lead, None, None, None, None, None, page())
            .unwrap();
        let board_reads = reads();
        let list = w
            .core
            .crew_flow_tasks(&w.lead, None, None, None, page())
            .unwrap();
        let list_reads = reads();
        let waits = w
            .core
            .needs_you_all(crate::crew::needs_you::Scope::Crew(&w.lead))
            .unwrap();
        let wait_reads = reads();
        let map = w.core.crew_flow_map(&w.lead).await.unwrap();
        let map_reads = reads();
        let digest = w
            .core
            .crew_outcome_digest(&project, 0, 2_000_000_000_000)
            .unwrap();
        assert_eq!(digest.total_candidates, n as u64);
        let digest_reads = reads();
        let calls = [board_reads, list_reads, wait_reads, map_reads, digest_reads];
        eprintln!("{n} tasks [board, list, waits, map, digest] SELECTs {calls:?}");
        assert!(calls.into_iter().all(|c| c > 0 && c < 50), "{calls:?}");
        if let Some(smaller) = previous {
            assert_eq!(calls, smaller);
        }
        previous = Some(calls);
        assert_eq!(board.total as usize, n);
        assert_eq!(
            board
                .columns
                .iter()
                .find(|c| c.column == FlowColumnId::NeedsYou)
                .unwrap()
                .count as usize,
            n / 5
        );
        assert_eq!(waits.len(), n / 5);
        assert_eq!(map.truncated, n > 64);
        let c = list.counts;
        let fifth = (n / 5) as u32;
        assert_eq!(
            (c.all, c.needs_you, c.reviewing, c.failed, c.passed),
            (n as u32, fifth, 0, fifth, fifth)
        );
        let mut expected = (0..n).rev().collect::<Vec<_>>();
        expected.sort_by_key(|i| i % 5 != 0);
        assert!(!list.tasks.is_empty());
        for (row, i) in list.tasks.iter().zip(expected) {
            assert_eq!(row.id, format!("sha256:{i:064x}"));
        }
    }
}

#[tokio::test]
async fn measure_full_board_on_500_tasks() {
    let w = crew(arc(|_, _| Turn::Silent)).await;
    seed(&w, 0, 500);
    let load = || {
        let now = Instant::now();
        let response = w
            .core
            .crew_flow_board(&w.lead, None, None, None, None, None, page())
            .unwrap();
        assert_eq!(response.total, 500);
        now.elapsed()
    };
    load();
    let mut samples = [(); 9].map(|_| load());
    samples.sort();
    eprintln!("500 tasks, full board API, median of 9: {:?}", samples[4]);
}
