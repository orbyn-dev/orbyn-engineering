use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::json;
use tokio::sync::{Barrier, Mutex, Notify};
use tokio_util::sync::CancellationToken;

use crate::optimizations::{
    OptimizationFlags, execute_step_proposals_with_barrier, is_read_only_tool,
};
use crate::tools::{HostPort, ToolOutcome, ToolProposal};

fn proposal(call_id: &str, name: &str, path: &str) -> ToolProposal {
    ToolProposal {
        call_id: call_id.into(),
        name: name.into(),
        arguments: json!({ "path": path }),
    }
}

fn completed(content: &str) -> ToolOutcome {
    ToolOutcome::Completed {
        content: content.into(),
        truncated: false,
    }
}

#[test]
fn read_only_tool_classification_fails_closed() {
    for ro in ["read_file", "list_files", "search_files", "stat_file"] {
        assert!(is_read_only_tool(ro));
    }
    for rw in [
        "edit_file",
        "write_file",
        "delete_file",
        "apply_patch",
        "run_command",
        "unknown_custom_tool",
    ] {
        assert!(!is_read_only_tool(rw));
    }
}

struct OverlapOrderHost {
    both_started: Arc<Barrier>,
    second_finished: Arc<Notify>,
    completion_order: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl HostPort for OverlapOrderHost {
    async fn execute_tool(
        &self,
        proposal: ToolProposal,
        _cancel: CancellationToken,
    ) -> ToolOutcome {
        self.both_started.wait().await;
        if proposal.call_id == "call-1" {
            self.second_finished.notified().await;
            self.completion_order
                .lock()
                .await
                .push(proposal.call_id.clone());
        } else {
            self.completion_order
                .lock()
                .await
                .push(proposal.call_id.clone());
            self.second_finished.notify_one();
        }
        completed(&format!("content-{}", proposal.call_id))
    }
}

#[tokio::test]
async fn parallel_reads_overlap_concurrently_and_preserve_call_id_order() {
    let completion_order = Arc::new(Mutex::new(Vec::new()));
    let host = Arc::new(OverlapOrderHost {
        both_started: Arc::new(Barrier::new(2)),
        second_finished: Arc::new(Notify::new()),
        completion_order: Arc::clone(&completion_order),
    });

    let proposals = vec![
        proposal("call-1", "read_file", "a.rs"),
        proposal("call-2", "read_file", "b.rs"),
    ];
    let flags = OptimizationFlags::baseline().with_parallel_independent_reads(true, 4);
    let results = tokio::time::timeout(
        Duration::from_secs(2),
        execute_step_proposals_with_barrier(host, proposals, flags, CancellationToken::new()),
    )
    .await
    .expect("parallel reads should overlap and finish promptly");

    assert_eq!(*completion_order.lock().await, vec!["call-2", "call-1"]);
    let returned_ids: Vec<&str> = results.iter().map(|r| r.call_id.as_str()).collect();
    assert_eq!(returned_ids, vec!["call-1", "call-2"]);
    assert_eq!(results[0].outcome, completed("content-call-1"));
    assert_eq!(results[1].outcome, completed("content-call-2"));
}

struct WriteBarrierHost {
    pre_write_barrier: Arc<Barrier>,
    post_write_barrier: Arc<Barrier>,
    events: Arc<Mutex<Vec<String>>>,
    in_flight: Arc<AtomicUsize>,
    peak_in_flight: Arc<AtomicUsize>,
}

#[async_trait]
impl HostPort for WriteBarrierHost {
    async fn execute_tool(
        &self,
        proposal: ToolProposal,
        _cancel: CancellationToken,
    ) -> ToolOutcome {
        let active = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak_in_flight.fetch_max(active, Ordering::SeqCst);
        self.events
            .lock()
            .await
            .push(format!("start:{}", proposal.call_id));

        match proposal.call_id.as_str() {
            "r1" | "r2" => {
                self.pre_write_barrier.wait().await;
            }
            "r3" | "r4" => {
                self.post_write_barrier.wait().await;
            }
            _ => {}
        }

        self.events
            .lock()
            .await
            .push(format!("end:{}", proposal.call_id));
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        completed(&format!("ok:{}", proposal.call_id))
    }
}

#[tokio::test]
async fn write_barrier_serializes_mutations_between_parallel_read_batches() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let peak_in_flight = Arc::new(AtomicUsize::new(0));
    let host = Arc::new(WriteBarrierHost {
        pre_write_barrier: Arc::new(Barrier::new(2)),
        post_write_barrier: Arc::new(Barrier::new(2)),
        events: Arc::clone(&events),
        in_flight: Arc::new(AtomicUsize::new(0)),
        peak_in_flight: Arc::clone(&peak_in_flight),
    });

    let proposals = vec![
        proposal("r1", "read_file", "a.rs"),
        proposal("r2", "stat_file", "b.rs"),
        proposal("w1", "edit_file", "a.rs"),
        proposal("r3", "read_file", "a.rs"),
        proposal("r4", "search_files", "a.rs"),
    ];
    let flags = OptimizationFlags::baseline().with_parallel_independent_reads(true, 2);
    let results = tokio::time::timeout(
        Duration::from_secs(2),
        execute_step_proposals_with_barrier(host, proposals, flags, CancellationToken::new()),
    )
    .await
    .expect("write barrier execution should complete without deadlock");

    let returned_ids: Vec<&str> = results.iter().map(|r| r.call_id.as_str()).collect();
    assert_eq!(returned_ids, vec!["r1", "r2", "w1", "r3", "r4"]);
    assert_eq!(peak_in_flight.load(Ordering::SeqCst), 2);

    let log = events.lock().await;
    let pos = |label: &str| {
        log.iter()
            .position(|entry| entry == label)
            .expect("expected event in log")
    };
    assert!(pos("end:r1") < pos("start:w1"));
    assert!(pos("end:r2") < pos("start:w1"));
    assert!(pos("end:w1") < pos("start:r3"));
    assert!(pos("end:w1") < pos("start:r4"));
}

struct SerialCheckHost {
    in_flight: Arc<AtomicUsize>,
    peak_in_flight: Arc<AtomicUsize>,
}

#[async_trait]
impl HostPort for SerialCheckHost {
    async fn execute_tool(
        &self,
        proposal: ToolProposal,
        _cancel: CancellationToken,
    ) -> ToolOutcome {
        let active = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak_in_flight.fetch_max(active, Ordering::SeqCst);
        tokio::task::yield_now().await;
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        completed(&proposal.call_id)
    }
}

#[tokio::test]
async fn baseline_flag_executes_all_reads_serially() {
    let peak = Arc::new(AtomicUsize::new(0));
    let host = Arc::new(SerialCheckHost {
        in_flight: Arc::new(AtomicUsize::new(0)),
        peak_in_flight: Arc::clone(&peak),
    });

    let proposals = vec![
        proposal("r1", "read_file", "a.rs"),
        proposal("r2", "read_file", "b.rs"),
    ];
    let results = execute_step_proposals_with_barrier(
        host,
        proposals,
        OptimizationFlags::baseline(),
        CancellationToken::new(),
    )
    .await;

    assert_eq!(peak.load(Ordering::SeqCst), 1);
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].call_id, "r1");
    assert_eq!(results[1].call_id, "r2");
}

struct CancelWaitHost {
    started_count: Arc<AtomicUsize>,
    both_in_flight: Arc<Notify>,
    write_executed: Arc<AtomicUsize>,
}

#[async_trait]
impl HostPort for CancelWaitHost {
    async fn execute_tool(&self, proposal: ToolProposal, cancel: CancellationToken) -> ToolOutcome {
        if !is_read_only_tool(&proposal.name) {
            self.write_executed.fetch_add(1, Ordering::SeqCst);
            return completed("should not run");
        }
        if self.started_count.fetch_add(1, Ordering::SeqCst) + 1 == 2 {
            self.both_in_flight.notify_one();
        }
        cancel.cancelled().await;
        ToolOutcome::Cancelled
    }
}

#[tokio::test]
async fn cancellation_interrupts_in_flight_parallel_reads_immediately() {
    let both_in_flight = Arc::new(Notify::new());
    let write_executed = Arc::new(AtomicUsize::new(0));
    let host = Arc::new(CancelWaitHost {
        started_count: Arc::new(AtomicUsize::new(0)),
        both_in_flight: Arc::clone(&both_in_flight),
        write_executed: Arc::clone(&write_executed),
    });

    let cancel = CancellationToken::new();
    let cancel_trigger = cancel.clone();
    let notify_ref = Arc::clone(&both_in_flight);
    tokio::spawn(async move {
        notify_ref.notified().await;
        cancel_trigger.cancel();
    });

    let proposals = vec![
        proposal("r1", "read_file", "a.rs"),
        proposal("r2", "read_file", "b.rs"),
        proposal("w1", "edit_file", "a.rs"),
    ];
    let flags = OptimizationFlags::baseline().with_parallel_independent_reads(true, 4);
    let results = tokio::time::timeout(
        Duration::from_secs(2),
        execute_step_proposals_with_barrier(host, proposals, flags, cancel),
    )
    .await
    .expect("cancellation should abort in-flight parallel reads immediately");

    let ids: Vec<&str> = results.iter().map(|r| r.call_id.as_str()).collect();
    assert_eq!(ids, vec!["r1", "r2", "w1"]);
    assert!(results.iter().all(|r| r.outcome == ToolOutcome::Cancelled));
    assert_eq!(write_executed.load(Ordering::SeqCst), 0);
}

struct PanicAndGrantHost;

#[async_trait]
impl HostPort for PanicAndGrantHost {
    async fn execute_tool(
        &self,
        proposal: ToolProposal,
        _cancel: CancellationToken,
    ) -> ToolOutcome {
        match proposal.call_id.as_str() {
            "panic-read" => panic!("simulated read host panic"),
            "denied-read" => ToolOutcome::Denied {
                reason: "grant revoked".into(),
            },
            other => completed(other),
        }
    }
}

#[tokio::test]
async fn panicked_parallel_read_reports_failed_never_cancelled_and_grant_denial_is_preserved() {
    let host = Arc::new(PanicAndGrantHost);
    let proposals = vec![
        proposal("ok-read", "read_file", "a.rs"),
        proposal("panic-read", "read_file", "b.rs"),
        proposal("denied-read", "stat_file", "secret.env"),
    ];
    let flags = OptimizationFlags::baseline().with_parallel_independent_reads(true, 3);
    let results =
        execute_step_proposals_with_barrier(host, proposals, flags, CancellationToken::new()).await;

    let ids: Vec<&str> = results.iter().map(|r| r.call_id.as_str()).collect();
    assert_eq!(ids, vec!["ok-read", "panic-read", "denied-read"]);
    assert_eq!(results[0].outcome, completed("ok-read"));
    assert_eq!(
        results[1].outcome,
        ToolOutcome::Failed {
            reason: "parallel read task failed".into(),
        }
    );
    assert_eq!(
        results[2].outcome,
        ToolOutcome::Denied {
            reason: "grant revoked".into(),
        }
    );
}
