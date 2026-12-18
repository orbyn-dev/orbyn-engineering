//! Order 3 Slice 3: bounded host trigger at a safe boundary, default OFF, and retry-once
//! after a confirmed context rejection with one successful reduction.

mod policy;
mod usage;

use super::*;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use orbyn_contracts::ThreadUsage;

use crate::testing::poll_until;

async fn wait_until(mut check: impl FnMut() -> bool, what: &str) {
    poll_until(Duration::from_secs(30), || check().then_some(()))
        .await
        .unwrap_or_else(|| panic!("{what} did not happen"));
}

fn recovery_events(core: &Core, thread: &str) -> Vec<Value> {
    core.store
        .events_after(thread, 0, 1_000)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == "context.recovery" => Some(value),
            _ => None,
        })
        .collect()
}

fn recovery_codes(core: &Core, thread: &str) -> Vec<String> {
    recovery_events(core, thread)
        .iter()
        .map(|event| event["code"].as_str().unwrap().to_owned())
        .collect()
}

fn count_code(core: &Core, thread: &str, code: &str) -> usize {
    recovery_codes(core, thread)
        .iter()
        .filter(|value| value.as_str() == code)
        .count()
}

fn event_kind(event: &AgUiEvent) -> String {
    match event {
        AgUiEvent::TextMessageContent { message_id, delta } => {
            format!("text({message_id},{delta:?})")
        }
        AgUiEvent::ToolCallStart { .. } => "tool_start".into(),
        AgUiEvent::ToolCallEnd { .. } => "tool_end".into(),
        AgUiEvent::ToolCallResult { .. } => "tool_result".into(),
        AgUiEvent::RunError { code, message } => format!("run_error({code:?},{message:?})"),
        AgUiEvent::Custom { name, .. } => format!("custom({name})"),
        AgUiEvent::RunStarted { .. } => "run_started".into(),
        AgUiEvent::RunFinished { .. } => "run_finished".into(),
        _ => "other".into(),
    }
}

fn event_trace(core: &Core, thread: &str) -> Vec<String> {
    core.store
        .events_after(thread, 0, 1_000)
        .unwrap()
        .into_iter()
        .map(|row| {
            format!(
                "{}:{}:{}",
                row.seq,
                row.run_id.as_deref().unwrap_or("-"),
                event_kind(&row.event)
            )
        })
        .collect()
}

async fn wait_code(core: &Core, thread: &str, code: &str) {
    let mut seen = Vec::new();
    let reached = poll_until(Duration::from_secs(30), || {
        let codes = recovery_codes(core, thread);
        if codes.iter().any(|value| value == code) {
            Some(())
        } else {
            seen = codes;
            None
        }
    })
    .await;
    assert!(
        reached.is_some(),
        "{code} did not happen; codes={seen:?}; events={:?}",
        event_trace(core, thread)
    );
}

fn enable_host_trigger(core: &Core, thread: &str) {
    let project = core.store.thread(thread).unwrap().project_id;
    core.set_preferences(
        Some(&project),
        &BTreeMap::from([("context_recovery_host_trigger".into(), json!(true))]),
    )
    .unwrap();
}

fn usage_event(total: u64, window: Option<u64>) -> EngineEvent {
    EngineEvent::Usage(ThreadUsage {
        total_tokens: Some(total),
        context_window: window,
        raw: json!({"input": total, "output": 0}),
    })
}

fn compacting(value: Value) -> EngineEvent {
    AgUiEvent::Custom {
        name: "context.compacting".into(),
        value,
    }
    .into()
}

fn compacted(value: Value) -> EngineEvent {
    AgUiEvent::Custom {
        name: "context.compacted".into(),
        value,
    }
    .into()
}

/// One boundary trigger when the threshold is crossed; a second crossing in the same generation
/// does not trigger again.
#[tokio::test]
async fn host_trigger_fires_once_at_the_boundary_and_never_twice() {
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-host".into())).await;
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
        })
    });
    let f = fixture_family("kiro-host", "kiro", script).await;
    enable_host_trigger(&f.core, &f.thread);
    let project = f.core.store.thread(&f.thread).unwrap().project_id;
    assert_eq!(
        f.core
            .preference("context_recovery_host_trigger", Some(&project))
            .unwrap(),
        json!(true)
    );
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
    assert_eq!(count_code(&f.core, &f.thread, "owner_selected"), 1);
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        1
    );
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_completed"),
        1
    );
    assert_eq!(count_code(&f.core, &f.thread, "host_compaction_failed"), 0);
    assert_eq!(
        count_code(&f.core, &f.thread, "manual_compaction_recorded"),
        1
    );
    assert_eq!(count_code(&f.core, &f.thread, "native_compacted"), 1);
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 2);

    // Cross the threshold again in the same generation: the attempt is already spent, so the
    // boundary records a dedupe and never starts a second compact.
    let second = f.core.runs.admit(&f.thread, "again", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &second.id).await,
        RunState::Completed
    );
    wait_code(&f.core, &f.thread, "host_compaction_deduped").await;
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 3);
    assert_eq!(count_code(&f.core, &f.thread, "host_compaction_deduped"), 1);
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        1
    );
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_completed"),
        1
    );
    // The retry run restored context after the host compaction; that is recorded once.
    assert_eq!(count_code(&f.core, &f.thread, "native_reconciled"), 1);
}

/// Default OFF: even a HostTriggered route over threshold does not trigger without opt-in.
#[tokio::test]
async fn host_trigger_is_off_by_default() {
    let script: Script = Arc::new(move |_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-off".into())).await;
            let _ = events.send(usage_event(900, Some(1000))).await;
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("kiro-off", "kiro", script).await;
    let project = f.core.store.thread(&f.thread).unwrap().project_id;
    assert_eq!(
        f.core
            .preference("context_recovery_host_trigger", Some(&project))
            .unwrap(),
        json!(false)
    );
    let run = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    // Await the same hook the run-end path calls; disabled means it is a no-op.
    f.core
        .runs
        .recovery_after_run(&f.thread, &run.id, "hello")
        .await;
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 1);
    let codes = recovery_codes(&f.core, &f.thread);
    assert!(
        !codes.iter().any(|code| code.starts_with("host_compaction")),
        "{codes:?}"
    );
    assert!(
        !codes.iter().any(|code| code == "threshold_not_met"),
        "{codes:?}"
    );
}

/// Unknown capacity never triggers and records the closed reason.
#[tokio::test]
async fn capacity_unknown_never_host_triggers() {
    let script: Script = Arc::new(move |_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-unknown".into())).await;
            // No provider window and no model window: coveredTokens is not occupancy evidence.
            let _ = events
                .send(EngineEvent::Usage(ThreadUsage {
                    total_tokens: Some(900),
                    context_window: None,
                    raw: json!({"coveredTokens": 180000, "coveredItems": 12}),
                }))
                .await;
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("kiro-unknown", "kiro", script).await;
    enable_host_trigger(&f.core, &f.thread);
    let run = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    wait_code(&f.core, &f.thread, "capacity_unknown").await;
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 1);
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        0
    );
}

/// Context rejection on a HostTriggered route: one host compaction reduces, one retry runs, the
/// second rejection stops with retry_exhausted and a checkpoint; nothing retries again.
#[tokio::test]
async fn host_rejection_triggers_one_compaction_then_one_retry_and_stops() {
    let calls = Arc::new(AtomicUsize::new(0));
    let script: Script = {
        let calls = Arc::clone(&calls);
        Arc::new(move |spec: RunSpec, events, _| {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("s-retry".into())).await;
                match (spec.kind, call) {
                    (RunKind::Compact, _) => {
                        let _ = events.send(compacting(json!({"trigger": "manual"}))).await;
                        let _ = events
                            .send(compacted(json!({"trigger": "manual", "afterTokens": 100})))
                            .await;
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Completed))
                            .await;
                    }
                    (_, 0) => {
                        let _ = events.send(usage_event(200, Some(1000))).await;
                        let _ = events.send(text("hello")).await;
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Completed))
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
    let f = fixture_family("kiro-retry", "kiro", script).await;
    enable_host_trigger(&f.core, &f.thread);
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    wait_code(&f.core, &f.thread, "threshold_not_met").await;

    let rejected = f.core.runs.admit(&f.thread, "retry me", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &rejected.id).await,
        RunState::Failed
    );
    wait_code(&f.core, &f.thread, "retry_exhausted").await;
    wait_until(
        || f.core.store.run_count(&f.thread).unwrap() >= 4,
        "retry run",
    )
    .await;

    let codes = recovery_codes(&f.core, &f.thread);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        4,
        "runs: turn, rejected, compact, retry: {codes:?}"
    );
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 4);
    assert_eq!(count_code(&f.core, &f.thread, "context_rejected"), 2);
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        1
    );
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_completed"),
        1
    );
    assert_eq!(count_code(&f.core, &f.thread, "host_compaction_failed"), 0);
    assert_eq!(
        count_code(&f.core, &f.thread, "manual_compaction_recorded"),
        1
    );
    assert_eq!(count_code(&f.core, &f.thread, "native_compacted"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "reduction_succeeded"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "retry_allowed"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "retry_exhausted"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "checkpoint_saved"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "replay_unsafe"), 0);
    assert_eq!(count_code(&f.core, &f.thread, "unsupported_route"), 0);
    assert_eq!(count_code(&f.core, &f.thread, "native_reconciled"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "owner_selected"), 1);
    let position = |code: &str| codes.iter().position(|value| value == code).unwrap();
    assert!(position("host_compaction_requested") < position("manual_compaction_recorded"));
    assert!(
        position("retry_allowed")
            < codes
                .iter()
                .rposition(|value| value == "context_rejected")
                .unwrap()
    );
    assert_eq!(codes.last().map(String::as_str), Some("retry_exhausted"));
}

/// A rejection after the run acted (tool call/assistant text) never retries and never host-triggers.
#[tokio::test]
async fn acted_context_rejection_never_retries_or_host_triggers() {
    let calls = Arc::new(AtomicUsize::new(0));
    let script: Script = {
        let calls = Arc::clone(&calls);
        Arc::new(move |_, events, _| {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("s-act".into())).await;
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
                                tool_call_id: "tc-act".into(),
                                tool_call_name: "Read".into(),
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
    let f = fixture_family("kiro-acted", "kiro", script).await;
    enable_host_trigger(&f.core, &f.thread);
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    wait_code(&f.core, &f.thread, "threshold_not_met").await;
    let rejected = f.core.runs.admit(&f.thread, "act", "t").unwrap();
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
    assert_eq!(count_code(&f.core, &f.thread, "retry_exhausted"), 0);
}

/// An Unsupported route names the cause and pauses with the existing handoff preserved.
#[tokio::test]
async fn unsupported_route_rejection_pauses_with_checkpoint_and_named_cause() {
    let calls = Arc::new(AtomicUsize::new(0));
    let script: Script = {
        let calls = Arc::clone(&calls);
        Arc::new(move |_, events, _| {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("s-fx".into())).await;
                if call == 0 {
                    let _ = events.send(usage_event(200, None)).await;
                    let _ = events.send(text("hello")).await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                } else {
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Failed(
                            "context length exceeded".into(),
                        )))
                        .await;
                }
            })
        })
    };
    let f = fixture_family("fx-reject", "fx", script).await;
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    let rejected = f.core.runs.admit(&f.thread, "again", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &rejected.id).await,
        RunState::Failed
    );
    wait_code(&f.core, &f.thread, "unsupported_route").await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 2);
    assert_eq!(count_code(&f.core, &f.thread, "context_rejected"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "checkpoint_saved"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "unsupported_route"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "retry_allowed"), 0);
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        0
    );
    assert_eq!(
        recovery_codes(&f.core, &f.thread)
            .last()
            .map(String::as_str),
        Some("unsupported_route")
    );
}

/// A native reduction observed in the rejected run allows the same single retry; the second
/// rejection is retry_exhausted, and a NativeAuto route never host-triggers.
#[tokio::test]
async fn native_reduction_allows_one_retry_then_retry_exhausted() {
    let calls = Arc::new(AtomicUsize::new(0));
    let script: Script = {
        let calls = Arc::clone(&calls);
        Arc::new(move |_, events, _| {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("s-native".into())).await;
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
    let f = fixture_family("claude-native-retry", "claude", script).await;
    enable_host_trigger(&f.core, &f.thread);
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    let rejected = f.core.runs.admit(&f.thread, "second", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &rejected.id).await,
        RunState::Failed
    );
    wait_code(&f.core, &f.thread, "retry_exhausted").await;
    wait_until(
        || f.core.store.run_count(&f.thread).unwrap() >= 3,
        "retry run",
    )
    .await;

    let codes = recovery_codes(&f.core, &f.thread);
    assert_eq!(calls.load(Ordering::SeqCst), 3, "{codes:?}");
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 3);
    assert_eq!(count_code(&f.core, &f.thread, "context_rejected"), 2);
    assert_eq!(count_code(&f.core, &f.thread, "native_compacted"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "native_reconciled"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "reduction_succeeded"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "retry_allowed"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "retry_exhausted"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "checkpoint_saved"), 1);
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        0
    );
    assert_eq!(count_code(&f.core, &f.thread, "replay_unsafe"), 0);
    assert_eq!(codes.last().map(String::as_str), Some("retry_exhausted"));
}
