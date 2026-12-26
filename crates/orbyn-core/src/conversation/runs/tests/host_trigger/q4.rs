//! Q4 channel-bot exclusion and generation-bound pending retries.

use super::*;

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::agents::context_recovery::is_channel_bot_child;
use crate::store::NewThread;

fn channel_child(f: &Fixture, title: &str) -> String {
    let parent = f.core.store.thread(&f.thread).unwrap();
    f.core
        .store
        .create_thread(NewThread {
            project_id: parent.project_id,
            title: title.into(),
            engine: parent.engine,
            model: None,
            cwd: parent.cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(f.thread.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap()
        .id
}

#[tokio::test]
async fn channel_bot_never_host_triggers_or_retries() {
    let child_calls = Arc::new(AtomicUsize::new(0));
    let script: Script = {
        let child_calls = Arc::clone(&child_calls);
        Arc::new(move |spec: RunSpec, events, _| {
            // The parent gets the existing "Delegated thread ... ended" report runs; answer
            // those completed so they neither fail nor disturb the child's Q4 assertions.
            if spec.prompt.contains("Delegated thread") {
                return tokio::spawn(async move {
                    let _ = events.send(EngineEvent::Session("s-parent".into())).await;
                    let _ = events.send(text("noted")).await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                });
            }
            let call = child_calls.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("s-channel".into())).await;
                if call == 0 {
                    let _ = events.send(usage_event(900, Some(1000))).await;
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
    let f = fixture_family("kiro-channel-q4", "kiro", script).await;
    enable_host_trigger(&f.core, &f.thread);
    let child = channel_child(&f, "Crew @builder");
    let child_thread = f.core.store.thread(&child).unwrap();
    assert!(
        is_channel_bot_child(&child_thread),
        "persisted Crew @ subagent"
    );
    assert!(!is_channel_bot_child(
        &f.core.store.thread(&f.thread).unwrap()
    ));

    // A channel bot crossing the threshold must not host-trigger.
    let first = f.core.runs.admit(&child, "hello", "crew").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    f.core
        .runs
        .recovery_after_run(&child, &first.id, Some("hello"))
        .await;
    assert_eq!(f.core.store.run_count(&child).unwrap(), 1);
    assert_eq!(count_code(&f.core, &child, "host_compaction_requested"), 0);
    assert_eq!(count_code(&f.core, &child, "threshold_not_met"), 0);

    // A context rejection must not retry or host-compact; Q4 pauses on the channel path.
    let rejected = f.core.runs.admit(&child, "again", "crew").unwrap();
    assert_eq!(
        until_terminal(&f.core, &rejected.id).await,
        RunState::Failed
    );
    wait_code(&f.core, &child, "replay_unsafe").await;
    let codes = recovery_codes(&f.core, &child);
    assert_eq!(child_calls.load(Ordering::SeqCst), 2, "codes={codes:?}");
    assert_eq!(f.core.store.run_count(&child).unwrap(), 2);
    assert_eq!(count_code(&f.core, &child, "context_rejected"), 1);
    assert_eq!(count_code(&f.core, &child, "replay_unsafe"), 1);
    assert_eq!(count_code(&f.core, &child, "retry_allowed"), 0);
    assert_eq!(count_code(&f.core, &child, "host_compaction_requested"), 0);
    assert_eq!(count_code(&f.core, &child, "retry_exhausted"), 0);
    // The parent's "Delegated thread ended" reports never host-trigger either.
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        0
    );
}

#[tokio::test]
async fn pending_retry_is_generation_bound_and_stops_with_stale_generation() {
    let calls = Arc::new(AtomicUsize::new(0));
    let script: Script = {
        let calls = Arc::clone(&calls);
        Arc::new(move |spec: RunSpec, events, _| {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                match (spec.kind, call) {
                    (RunKind::Compact, _) => {
                        // The session changes before the host compaction finishes: the held retry
                        // belongs to the old generation and must not be replayed.
                        let _ = events
                            .send(EngineEvent::Session("s-generation-new".into()))
                            .await;
                        let _ = events.send(compacting(json!({"trigger": "manual"}))).await;
                        let _ = events
                            .send(compacted(json!({"trigger": "manual", "afterTokens": 100})))
                            .await;
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Completed))
                            .await;
                    }
                    (_, 0) => {
                        let _ = events
                            .send(EngineEvent::Session("s-generation".into()))
                            .await;
                        let _ = events.send(usage_event(200, Some(1000))).await;
                        let _ = events.send(text("hello")).await;
                        let _ = events
                            .send(EngineEvent::Finished(EngineOutcome::Completed))
                            .await;
                    }
                    _ => {
                        let _ = events
                            .send(EngineEvent::Session("s-generation".into()))
                            .await;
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
    let f = fixture_family("kiro-generation", "kiro", script).await;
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
    wait_code(&f.core, &f.thread, "stale_generation").await;

    let codes = recovery_codes(&f.core, &f.thread);
    assert_eq!(calls.load(Ordering::SeqCst), 3, "{codes:?}");
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 3);
    assert_eq!(count_code(&f.core, &f.thread, "context_rejected"), 1);
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_requested"),
        1
    );
    assert_eq!(
        count_code(&f.core, &f.thread, "host_compaction_completed"),
        1
    );
    assert_eq!(count_code(&f.core, &f.thread, "stale_generation"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "checkpoint_saved"), 1);
    assert_eq!(count_code(&f.core, &f.thread, "reduction_succeeded"), 0);
    assert_eq!(count_code(&f.core, &f.thread, "retry_allowed"), 0);
    assert_eq!(count_code(&f.core, &f.thread, "retry_exhausted"), 0);
    assert_eq!(codes.last().map(String::as_str), Some("stale_generation"));
}
