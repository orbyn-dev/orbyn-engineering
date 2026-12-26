//! The daemon probes confinement before advertising or approving commands.
//! A scripted proposal still exercises the host's refusal on Windows.

use std::path::Path;

use orbyn_core::store::{HarnessReceiptState, Store};
use serde_json::json;

use super::harness_crew::{approve, assert_no_workers, has_all, task_id_of};
use super::routing_mock::LoopbackProviderServer;
use crate::support::{Service, text_of};

async fn assert_refused(svc: &Service, thread: &str, report: &str, reason: &str) {
    assert_eq!(svc.finished(thread).await, "completed");
    let text = text_of(&svc.all_events(thread).await);
    assert!(
        text.contains(&format!("{report}: denied: {reason}")),
        "expected {report} refusal ({reason}); report present={}, denial present={}, exit reported={}",
        text.contains(report),
        text.contains("denied:"),
        text.contains("exit_code")
    );
    assert!(!text.contains("exit_code") && !text.contains("\"status\":\"passed\""));
    assert_eq!(svc.json("/api/approvals?state=pending").await, json!([]));
}

pub(super) async fn finish_verification(
    svc: &Service,
    thread: &str,
    profile: &str,
    report: &str,
    evidence: &[&str],
) {
    if cfg!(windows) {
        assert_refused(
            svc,
            thread,
            report,
            "verification command execution is disabled",
        )
        .await;
    } else {
        assert_eq!(
            approve(svc, "command").await["detail"]["profile_id"],
            profile
        );
        assert_eq!(svc.finished(thread).await, "completed");
        let text = text_of(&svc.all_events(thread).await);
        assert!(text.contains(report), "missing {report}");
        has_all(&text, evidence);
    }
}

pub(super) fn assert_coding_receipts(data: &Path, run: &str) {
    let store = Store::open(&data.join("orbyn.sqlite3"), "inspect-coding").expect("open store");
    let receipts = store.list_harness_receipts(run).expect("receipts");
    assert_eq!(receipts.len(), if cfg!(windows) { 1 } else { 2 });
    assert!(
        receipts
            .iter()
            .all(|r| r.state == HarnessReceiptState::Completed)
    );
    if cfg!(windows) {
        assert_eq!(receipts[0].tool_name, "edit_file");
    }
}

/// A verification task invalidates the whole batch before any worker can start.
pub(super) async fn assert_batch_refused(
    svc: Service,
    thread: &str,
    run: &str,
    data: &Path,
    server: &LoopbackProviderServer,
    prior_requests: usize,
    report: &str,
) {
    assert_refused(&svc, thread, report, "verification disabled").await;
    assert!(
        server.post_requests()[prior_requests..]
            .iter()
            .all(|req| task_id_of(req).is_none())
    );
    assert_no_workers(data);
    svc.stop().await;
    let store = Store::open(&data.join("orbyn.sqlite3"), "inspect-crew").expect("open store");
    assert!(
        store
            .list_harness_receipts(run)
            .expect("receipts")
            .is_empty()
    );
}
