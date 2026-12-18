//! Order 3 Slice 1: route declaration observation through `context.recovery`.
//!
//! Split into this module (Core integration, static refusals, direct record checks),
//! `failures` (owner/manual/unsupported failure codes) and `ordering` (synthetic completion,
//! stale generation, fresh-to-session order, id/no-id duplicates).

mod failures;
mod ordering;

use super::*;

use crate::CoreError;
use crate::agents::context_recovery::{
    CompactionRoute, RecoveryCode, RecoveryTracker, TerminalOutcome, observe_terminal, parse_record,
};

fn recovery_events(core: &Core, thread: &str) -> Vec<Value> {
    core.store
        .events_after(thread, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|record| match record.event {
            AgUiEvent::Custom { name, value } if name == "context.recovery" => Some(value),
            _ => None,
        })
        .collect()
}

fn codes(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .map(|event| event["code"].as_str().unwrap())
        .collect()
}

fn custom_seqs(core: &Core, thread: &str, wanted: &str) -> Vec<i64> {
    core.store
        .events_after(thread, 0, 500)
        .unwrap()
        .into_iter()
        .filter(|record| matches!(&record.event, AgUiEvent::Custom { name, .. } if name == wanted))
        .map(|record| record.seq)
        .collect()
}

fn first_custom_seq(core: &Core, thread: &str, wanted: &str) -> i64 {
    custom_seqs(core, thread, wanted)[0]
}

#[tokio::test]
async fn native_compaction_is_observed_once_and_a_provider_copy_is_dropped() {
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-native".into())).await;
            if spec.kind == RunKind::Compact {
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.recovery".into(),
                            value: json!({"schema": 1, "code": "native_compacted", "forged": true}),
                        }
                        .into(),
                    )
                    .await;
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacting".into(),
                            value: json!({"trigger": "manual"}),
                        }
                        .into(),
                    )
                    .await;
                let compacted = json!({"trigger": "manual", "afterTokens": 350});
                for _ in 0..2 {
                    let _ = events
                        .send(
                            AgUiEvent::Custom {
                                name: "context.compacted".into(),
                                value: compacted.clone(),
                            }
                            .into(),
                        )
                        .await;
                }
            } else {
                let _ = events.send(text("hi")).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("claude-native", "claude", script).await;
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
    assert!(!stored.iter().any(|event| event.get("forged").is_some()));
    let owner = parse_record(&stored[0]).unwrap();
    assert_eq!(owner.generation, "session:claude-native:s-native");
    assert_eq!(owner.route_version, "claude-cli");
    assert_eq!(
        owner.owner,
        crate::agents::context_recovery::OwnerLabel::Native
    );
    assert!(!owner.after_compaction);
    let manual = parse_record(&stored[1]).unwrap();
    assert_eq!(manual.code, RecoveryCode::ManualCompactionRecorded);
    assert_eq!(
        manual.owner,
        crate::agents::context_recovery::OwnerLabel::Manual
    );
    let native = parse_record(&stored[2]).unwrap();
    assert_eq!(native.code, RecoveryCode::NativeCompacted);
    assert!(native.after_compaction);
    assert_eq!((native.compaction, native.retry), (1, 0));
    let first_compacted = first_custom_seq(&f.core, &f.thread, "context.compacted");
    assert_eq!(
        native.episode,
        Some(format!("compaction:{first_compacted}"))
    );
    // Existing pump behaviour is unchanged: both provider events remain on the timeline.
    let provider_events = f
        .core
        .store
        .events_after(&f.thread, 0, 500)
        .unwrap()
        .into_iter()
        .filter(|record| {
            matches!(&record.event, AgUiEvent::Custom { name, .. } if name == "context.compacted")
        })
        .count();
    assert_eq!(provider_events, 2);
}

#[tokio::test]
async fn static_unsupported_route_is_refused_and_never_offered() {
    let script: Script = Arc::new(|_, _, _| tokio::spawn(async {}));
    let f = fixture_family("fx-static", "fx", script).await;
    let commands = f.core.slash_commands(&f.thread, false).await.unwrap();
    assert!(
        !commands.iter().any(|command| command.name == "compact"),
        "{commands:?}"
    );
    let error = f.core.runs.admit(&f.thread, "/compact", "t").unwrap_err();
    assert!(
        matches!(error, CoreError::Unsupported(ref message) if message == crate::agents::context_recovery::UNSUPPORTED_COMPACT_MESSAGE),
        "{error:?}"
    );
    let error = f.core.runs.enqueue(&f.thread, "/compact", &[]).unwrap_err();
    assert!(matches!(error, CoreError::Unsupported(_)), "{error:?}");
    assert!(f.core.store.list_queue(&f.thread).unwrap().is_empty());
    assert!(f.core.store.thread(&f.thread).unwrap().active_run.is_none());
    let stored = recovery_events(&f.core, &f.thread);
    assert_eq!(codes(&stored)[0], "owner_selected", "{stored:?}");
    assert!(
        codes(&stored)
            .iter()
            .skip(1)
            .all(|code| *code == "unsupported_route"),
        "{stored:?}"
    );
    let refused = parse_record(stored.last().unwrap()).unwrap();
    assert_eq!(refused.code, RecoveryCode::UnsupportedRoute);
    assert_eq!(
        refused.owner,
        crate::agents::context_recovery::OwnerLabel::Unsupported
    );
    assert_eq!(
        refused.route_owner,
        crate::agents::context_recovery::CompactionOwner::Unsupported
    );
    assert_eq!(refused.route_version, "none");
    assert_eq!(refused.generation, format!("thread:fx-static:{}", f.thread));
    assert!(refused.run.is_none());
    assert!(!refused.after_compaction);
    assert_eq!((refused.compaction, refused.retry), (0, 0));
}

#[tokio::test]
async fn stale_generation_is_recorded_without_attributing_a_native_terminal() {
    let script: Script = Arc::new(move |_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-current".into())).await;
            let _ = events.send(text("hi")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("claude-stale", "claude", script).await;
    let run = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let thread = f.core.store.thread(&f.thread).unwrap();
    let route = CompactionRoute::native_auto("claude-cli");
    let mut tracker = RecoveryTracker::default();
    let outcome = observe_terminal(
        &f.core.store,
        &thread,
        &run.id,
        "session:claude-stale:stale",
        &route,
        &mut tracker,
        RecoveryCode::NativeCompacted,
        4242,
        &json!({"trigger": "auto"}),
    )
    .unwrap();
    assert_eq!(outcome, TerminalOutcome::Stale);
    let stored = recovery_events(&f.core, &f.thread);
    let stale = parse_record(stored.last().unwrap()).unwrap();
    assert_eq!(stale.code, RecoveryCode::StaleGeneration);
    assert_eq!(stale.generation, "session:claude-stale:stale");
    assert!(stale.run.is_none());
    assert_eq!(stale.episode, None);
    assert!(
        !stored
            .iter()
            .any(|event| event["code"] == "native_compacted"),
        "{stored:?}"
    );
}
