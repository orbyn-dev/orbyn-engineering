//! H1: recovery decisions on threads with more than 5,000 events. The old first-5,000-events
//! prefix hid the current run's actions/reduction and earlier attempts, retries, occupancy and
//! episode; these tests put each of those beyond that prefix.

use super::*;

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::agents::context_recovery::{
    OwnerLabel, current_generation, generation_owner, latest_injection_task,
};
use crate::agents::driver::{Failure, ThreadDisposition};
use crate::crew::channel_runner::context_restore;

const OLD_PREFIX_FILLERS: usize = 5_001;

#[tokio::test]
async fn acted_run_beyond_old_prefix_is_not_retried_or_host_triggered() {
    let calls = Arc::new(AtomicUsize::new(0));
    let script: Script = {
        let calls = Arc::clone(&calls);
        Arc::new(move |_, events, _| {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("s-long".into())).await;
                if call == 0 {
                    let _ = events.send(usage_event(200, Some(1000))).await;
                    let _ = events.send(text("hello")).await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                } else {
                    let _ = events
                        .send(
                            AgUiEvent::ToolCallStart {
                                tool_call_id: "tc-long".into(),
                                tool_call_name: "Write".into(),
                            }
                            .into(),
                        )
                        .await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Failed(
                            "context length exceeded".into(),
                        )))
                        .await;
                }
            })
        })
    };
    let f = fixture_family("kiro-long-acted", "kiro", script).await;
    enable_host_trigger(&f.core, &f.thread);
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    wait_code(&f.core, &f.thread, "threshold_not_met").await;
    seed_filler_events(&f.core, &f.thread, OLD_PREFIX_FILLERS);

    let rejected = f.core.runs.admit(&f.thread, "write it", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &rejected.id).await,
        RunState::Failed
    );
    wait_code(&f.core, &f.thread, "replay_unsafe").await;

    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 2);
    assert_eq!(count_code(&f.core, &f.thread, "context_rejected"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "replay_unsafe"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "checkpoint_saved"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "owner_selected"), 1);
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        0
    );
    assert_eq!(count_code(&f.core, &f.thread, "retry_allowed"), 0);
}

#[tokio::test]
async fn native_reduction_and_used_retry_beyond_old_prefix_stop_after_one_retry() {
    let calls = Arc::new(AtomicUsize::new(0));
    let script: Script = {
        let calls = Arc::clone(&calls);
        Arc::new(move |_, events, _| {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("s-long".into())).await;
                match call {
                    0 => {
                        let _ = events.send(usage_event(200, Some(1000))).await;
                        let _ = events.send(text("hello")).await;
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Completed))
                            .await;
                    }
                    1 => {
                        let _ = events.send(compacting(json!({"trigger": "auto"}))).await;
                        let _ = events
                            .send(compacted(json!({"trigger": "auto", "afterTokens": 80})))
                            .await;
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Failed(
                                "context length exceeded".into(),
                            )))
                            .await;
                    }
                    _ => {
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Failed(
                                "context length exceeded".into(),
                            )))
                            .await;
                    }
                }
            })
        })
    };
    let f = fixture_family("kiro-long-retry", "kiro", script).await;
    enable_host_trigger(&f.core, &f.thread);
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    wait_code(&f.core, &f.thread, "threshold_not_met").await;
    seed_filler_events(&f.core, &f.thread, OLD_PREFIX_FILLERS);

    let rejected = f.core.runs.admit(&f.thread, "retry me", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &rejected.id).await,
        RunState::Failed
    );
    wait_code(&f.core, &f.thread, "retry_exhausted").await;
    wait_until(|| calls.load(Ordering::SeqCst) >= 3, "the one retry run").await;

    let codes = recovery_codes(&f.core, &f.thread);
    assert_eq!(calls.load(Ordering::SeqCst), 3, "{codes:?}");
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 3);
    assert_eq!(count_code(&f.core, &f.thread, "context_rejected"), 2);
    assert_eq!(count_code(&f.core, &f.thread, "reduction_succeeded"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "retry_allowed"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "retry_exhausted"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "checkpoint_saved"), 1);
    // The prior retry is beyond the old prefix: a second retry or a host attempt must not fire.
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        0
    );
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_completed"),
        0
    );
    assert_eq!(codes.last().map(String::as_str), Some("retry_exhausted"));
}

#[tokio::test]
async fn prior_host_attempt_beyond_old_prefix_is_not_repeated() {
    let calls = Arc::new(AtomicUsize::new(0));
    let script: Script = {
        let calls = Arc::clone(&calls);
        Arc::new(move |spec: RunSpec, events, _| {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("s-long".into())).await;
                if spec.kind == RunKind::Compact {
                    let _ = events.send(compacting(json!({"trigger": "manual"}))).await;
                    let _ = events
                        .send(compacted(json!({"trigger": "manual", "afterTokens": 100})))
                        .await;
                } else {
                    let _ = events.send(usage_event(900, Some(1000))).await;
                    let _ = events.send(text("ok")).await;
                }
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
                let _ = call;
            })
        })
    };
    let f = fixture_family("kiro-long-host", "kiro", script).await;
    enable_host_trigger(&f.core, &f.thread);
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    wait_until(
        || f.core.store.run_count(&f.thread).unwrap() >= 2,
        "host compact run",
    )
    .await;
    wait_code(&f.core, &f.thread, "host_compaction_completed").await;
    seed_filler_events(&f.core, &f.thread, OLD_PREFIX_FILLERS);

    let second = f.core.runs.admit(&f.thread, "again", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &second.id).await,
        RunState::Completed
    );
    wait_code(&f.core, &f.thread, "host_compaction_deduped").await;

    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 3);
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        1
    );
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_completed"),
        1
    );
    assert_eq!(count_code(&f.core, &f.thread, "host_compaction_deduped"), 1);
}

#[tokio::test]
async fn occupancy_and_episode_are_read_beyond_old_prefix() {
    let script: Script = Arc::new(move |_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-long".into())).await;
            let _ = events.send(compacting(json!({"trigger": "auto"}))).await;
            let _ = events
                .send(compacted(json!({"trigger": "auto", "afterTokens": 900})))
                .await;
            let _ = events.send(usage_event(900, Some(1000))).await;
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("kiro-long-occupancy", "kiro", script).await;
    enable_host_trigger(&f.core, &f.thread);
    // Put the run's own compacted/usage events beyond the old first-5,000-events prefix, and a
    // context-injection task record beyond it too (LOW1: latest_injection_task/generation_owner).
    seed_filler_events(&f.core, &f.thread, OLD_PREFIX_FILLERS);
    f.core
        .store
        .note_thread_event(
            &f.thread,
            "context.injection",
            json!({"task": "task-beyond-prefix"}),
        )
        .unwrap();

    let run = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    wait_code(&f.core, &f.thread, "host_compaction_completed").await;

    let compacted_row = f
        .core
        .store
        .custom_events_after(&f.thread, "context.compacted", 0, 1)
        .unwrap()
        .into_iter()
        .next()
        .expect("the run's compacted event");
    assert!(
        compacted_row.seq > OLD_PREFIX_FILLERS as i64,
        "the compacted event must be beyond the old prefix, was seq {}",
        compacted_row.seq
    );
    let requested = recovery_events(&f.core, &f.thread)
        .into_iter()
        .find(|value| value["code"] == "host_compaction_requested")
        .expect("one host compaction request");
    assert_eq!(
        requested["episode"],
        json!(format!("compaction:{}", compacted_row.seq)),
        "the request must carry the newest episode, read beyond the old prefix"
    );
    assert_eq!(
        count_code(&f.core, &f.thread, "owner_selected"),
        1,
        "owner selection must not duplicate after a long run"
    );
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        1
    );
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_completed"),
        1
    );
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 2);
    // LOW1: these two fixed-prefix reads must also see records beyond 5,000 events.
    assert_eq!(
        latest_injection_task(&f.core.store, &f.thread).as_deref(),
        Some("task-beyond-prefix")
    );
    let generation = current_generation(&f.core.store, &f.thread, Some(&run.id));
    assert_eq!(
        generation_owner(&f.core.store, &f.thread, &generation),
        Some(OwnerLabel::Host)
    );
}

/// LOW2: when a run both acted and reduced early, the run-end RunError code must still be read
/// (the classifier's evidence). The message is generic; only the code identifies the rejection.
#[tokio::test]
async fn run_error_code_at_run_end_survives_acted_and_reduced() {
    let calls = Arc::new(AtomicUsize::new(0));
    let script: Script = {
        let calls = Arc::clone(&calls);
        Arc::new(move |_, events, _| {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("s-code".into())).await;
                if call == 0 {
                    let _ = events.send(usage_event(200, Some(1000))).await;
                    let _ = events.send(text("hello")).await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                    return;
                }
                // Page 1: fillers. Page 2: acted + native reduction, then more fillers. Page 3:
                // the RunError row with the only context-rejection evidence.
                for i in 0..1_001 {
                    let _ = events
                        .send(
                            AgUiEvent::Custom {
                                name: "test.filler".into(),
                                value: json!({"i": i}),
                            }
                            .into(),
                        )
                        .await;
                }
                let _ = events
                    .send(
                        AgUiEvent::ToolCallStart {
                            tool_call_id: "tc-code".into(),
                            tool_call_name: "Read".into(),
                        }
                        .into(),
                    )
                    .await;
                let _ = events.send(compacting(json!({"trigger": "auto"}))).await;
                let _ = events
                    .send(compacted(json!({"trigger": "auto", "afterTokens": 80})))
                    .await;
                for i in 0..1_001 {
                    let _ = events
                        .send(
                            AgUiEvent::Custom {
                                name: "test.filler".into(),
                                value: json!({"i": i + 2_000}),
                            }
                            .into(),
                        )
                        .await;
                }
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::FailedWith(Failure {
                        message: "provider error".into(),
                        retry: None,
                        disposition: ThreadDisposition::Unknown,
                        code: Some("context_length_exceeded"),
                    })))
                    .await;
            })
        })
    };
    let f = fixture_family("kiro-long-code", "kiro", script).await;
    enable_host_trigger(&f.core, &f.thread);
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    wait_code(&f.core, &f.thread, "threshold_not_met").await;

    let rejected = f.core.runs.admit(&f.thread, "again", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &rejected.id).await,
        RunState::Failed
    );
    wait_code(&f.core, &f.thread, "replay_unsafe").await;

    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 2);
    assert_eq!(count_code(&f.core, &f.thread, "context_rejected"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "replay_unsafe"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "checkpoint_saved"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "retry_allowed"), 0);
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        0
    );
}

/// S3 pending-restore read on a >5,001-event thread: the selection and its compacted episode sit
/// beyond the old first-5,000-events prefix, with trailing filler after the pending request. The
/// same store-backed read that restart reconciliation uses for pending_restore must still see the
/// pending request even though it is not the newest row (newest compacted row + filtered/paged
/// selection rows, never the old prefix). Trailing filler stays within the 5,000-event tail; this
/// test proves prefix defeat and not-newest-row, not tail defeat.
#[tokio::test]
async fn pending_context_restore_beyond_old_prefix_is_read() {
    let script: Script = Arc::new(move |_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(EngineEvent::Session("s-long-restore".into()))
                .await;
            let _ = events.send(text("hello")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("kiro-long-restore", "kiro", script).await;
    enable_host_trigger(&f.core, &f.thread);
    seed_filler_events(&f.core, &f.thread, OLD_PREFIX_FILLERS);
    f.core
        .store
        .note_thread_event(&f.thread, "context.compacted", json!({"trigger": "auto"}))
        .unwrap();
    let compacted_seq = f
        .core
        .store
        .thread_event_tail(&f.thread, 1)
        .unwrap()
        .last()
        .expect("compacted row")
        .seq;
    assert!(
        compacted_seq > OLD_PREFIX_FILLERS as i64,
        "the compacted episode must be beyond the old prefix, was seq {compacted_seq}"
    );
    f.core
        .store
        .note_thread_event(
            &f.thread,
            "crew.context_restore",
            json!({
                "state": "requested",
                "episode": format!("compaction:{compacted_seq}"),
                "selection_id": "sel-long",
                "actor": "person",
                "at": "2026-12-19T00:00:00Z",
                "item_count": 0,
                "bytes": 0,
                "items": []
            }),
        )
        .unwrap();
    // The pending request is not the newest row either: trailing filler defeats a single-newest-row
    // shortcut, so the read uses the newest compacted row + filtered/paged restore rows. (Trailing
    // filler here stays inside the 5,000-event tail; this test does not claim tail defeat.)
    seed_filler_events(&f.core, &f.thread, 7);
    let state = context_restore::read_state_from_store(&f.core.store, &f.thread)
        .expect("pending restore must be readable beyond the old prefix and trailing filler");
    assert_eq!(state.state, "requested");
    assert_eq!(state.episode, format!("compaction:{compacted_seq}"));
    assert_eq!(state.selection_id, "sel-long");
    assert!(state.requested_at.starts_with("20"));
}
