//! Pump ordering: synthetic completion, stale generation, fresh-to-session, id/no-id duplicates.

use super::*;

use crate::agents::context_recovery::{CompactionOwner, OwnerLabel, RecoveryCode};

#[tokio::test]
async fn synthetic_manual_completion_is_observed_from_finalize() {
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        tokio::spawn(async move {
            if spec.kind == RunKind::Compact {
                // No provider compaction events: pump finalize writes the synthetic context.compacted.
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
                return;
            }
            let _ = events.send(EngineEvent::Session("s-synth".into())).await;
            let _ = events.send(text("hi")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("claude-synthetic", "claude", script).await;
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    let compact = f.core.runs.admit(&f.thread, "/compact", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &compact.id).await,
        RunState::Completed
    );

    let stored = recovery_events(&f.core, &f.thread);
    assert_eq!(
        codes(&stored),
        vec![
            "owner_selected",
            "manual_compaction_recorded",
            "native_compacted"
        ],
        "{stored:?}"
    );
    let native = parse_record(&stored[2]).unwrap();
    assert_eq!(native.generation, "session:claude-synthetic:s-synth");
    assert_eq!(native.run.as_deref(), Some(compact.id.as_str()));
    assert!(native.after_compaction);
    assert_eq!((native.compaction, native.retry), (1, 0));
    let seqs = custom_seqs(&f.core, &f.thread, "context.compacted");
    assert_eq!(seqs.len(), 1, "finalize wrote one synthetic event");
    assert_eq!(native.episode, Some(format!("compaction:{}", seqs[0])));
}

#[tokio::test]
async fn pump_records_stale_generation_when_the_session_changes_after_compacting() {
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        tokio::spawn(async move {
            if spec.kind == RunKind::Compact {
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacting".into(),
                            value: json!({"trigger": "manual"}),
                        }
                        .into(),
                    )
                    .await;
                // A mid-run session reset: the late terminal belongs to the earlier generation.
                let _ = events.send(EngineEvent::Session("s-new".into())).await;
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacted".into(),
                            value: json!({"trigger": "manual", "afterTokens": 120}),
                        }
                        .into(),
                    )
                    .await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
                return;
            }
            let _ = events.send(EngineEvent::Session("s-old".into())).await;
            let _ = events.send(text("hi")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("claude-session-reset", "claude", script).await;
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    let compact = f.core.runs.admit(&f.thread, "/compact", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &compact.id).await,
        RunState::Completed
    );

    let stored = recovery_events(&f.core, &f.thread);
    assert_eq!(
        codes(&stored),
        vec![
            "owner_selected",
            "manual_compaction_recorded",
            "stale_generation"
        ],
        "{stored:?}"
    );
    let stale = parse_record(&stored[2]).unwrap();
    assert_eq!(stale.code, RecoveryCode::StaleGeneration);
    assert_eq!(stale.generation, "session:claude-session-reset:s-old");
    assert_eq!(stale.run, None, "a stale observation is thread-level");
    assert_eq!(stale.episode, None);
    assert_eq!(stale.owner, OwnerLabel::Native);
    assert_eq!(stale.route_owner, CompactionOwner::NativeAuto);
    assert_eq!(stale.route_version, "claude-cli");
    assert!(!stale.after_compaction);
    assert_eq!((stale.compaction, stale.retry), (0, 0));
    assert!(
        !stored.iter().any(|event| matches!(
            event["code"].as_str(),
            Some(
                "native_compacted"
                    | "native_compaction_failed"
                    | "host_compaction_failed"
                    | "manual_compaction_failed"
            )
        )),
        "no native/owner failure may be attributed to the reset session: {stored:?}"
    );
    assert!(
        !stored
            .iter()
            .any(|event| event["generation"] == "session:claude-session-reset:s-new"),
        "the reset session was not adopted as this episode generation: {stored:?}"
    );
}

#[tokio::test]
async fn fresh_compact_records_the_provisional_generation_then_adopts_the_first_session() {
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        tokio::spawn(async move {
            if spec.kind == RunKind::Compact {
                let _ = events.send(EngineEvent::Session("s-new".into())).await;
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacting".into(),
                            value: json!({"trigger": "manual"}),
                        }
                        .into(),
                    )
                    .await;
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacted".into(),
                            value: json!({"trigger": "manual", "afterTokens": 90}),
                        }
                        .into(),
                    )
                    .await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
                return;
            }
            let _ = events.send(EngineEvent::Session("s-old".into())).await;
            let _ = events.send(text("hi")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("claude-fresh-compact", "claude", script).await;
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    f.core.store.clear_engine_session(&f.thread).unwrap();
    let compact = f.core.runs.admit(&f.thread, "/compact", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &compact.id).await,
        RunState::Completed
    );

    let stored = recovery_events(&f.core, &f.thread);
    assert_eq!(
        codes(&stored),
        vec![
            "owner_selected",
            "owner_selected",
            "manual_compaction_recorded",
            "owner_selected",
            "native_compacted"
        ],
        "{stored:?}"
    );
    // Index 0 is the earlier run's session generation; clearing the session starts a fresh one.
    let provisional = format!("fresh:claude-fresh-compact:{}", compact.id);
    let session = "session:claude-fresh-compact:s-new";
    for event in &stored[1..3] {
        let record = parse_record(event).unwrap();
        assert_eq!(record.generation, provisional, "{record:?}");
        assert_eq!(record.run.as_deref(), Some(compact.id.as_str()));
    }
    for event in &stored[3..] {
        let record = parse_record(event).unwrap();
        assert_eq!(record.generation, session, "{record:?}");
        assert_eq!(record.run.as_deref(), Some(compact.id.as_str()));
    }
    let native = parse_record(&stored[4]).unwrap();
    let seq = first_custom_seq(&f.core, &f.thread, "context.compacted");
    assert_eq!(native.episode, Some(format!("compaction:{seq}")));
    assert!(native.after_compaction);
}

#[tokio::test]
async fn id_bearing_and_id_less_terminal_rows_are_not_collapsed() {
    let script: Script = Arc::new(move |_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-id".into())).await;
            let _ = events
                .send(
                    AgUiEvent::Custom {
                        name: "context.compacting".into(),
                        value: json!({"trigger": "auto"}),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::Custom {
                        name: "context.compacted".into(),
                        value: json!({"trigger": "auto", "compactionId": "c1"}),
                    }
                    .into(),
                )
                .await;
            let _ = events
                .send(
                    AgUiEvent::Custom {
                        name: "context.compacted".into(),
                        value: json!({"trigger": "auto"}),
                    }
                    .into(),
                )
                .await;
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("claude-id-mix", "claude", script).await;
    let run = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);

    let stored = recovery_events(&f.core, &f.thread);
    assert_eq!(
        codes(&stored),
        vec!["owner_selected", "native_compacted", "native_compacted"],
        "an id-bearing row and an id-less row cannot be proven the same episode: {stored:?}"
    );
    let seqs = custom_seqs(&f.core, &f.thread, "context.compacted");
    assert_eq!(seqs.len(), 2);
    for (index, seq) in seqs.iter().enumerate() {
        let record = parse_record(&stored[index + 1]).unwrap();
        assert_eq!(record.episode, Some(format!("compaction:{seq}")));
        assert!(record.after_compaction);
        assert_eq!((record.compaction, record.retry), (1, 0));
    }
}
