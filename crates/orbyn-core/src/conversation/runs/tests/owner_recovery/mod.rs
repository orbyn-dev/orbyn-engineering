//! Order 3 Slice 2: one owner per generation, native reconciliation and after-compaction sources.

use super::*;

use crate::agents::context_recovery::{
    CompactionRoute, OwnerLabel, RecoveryCode, drops_compaction_capability, ensure_owner_selected,
    generation_owner, parse_record, read_records, read_summary, required_sources_unavailable,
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

#[tokio::test]
async fn native_auto_owner_is_recorded_once_and_no_host_action_runs() {
    let script: Script = Arc::new(move |_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-owner".into())).await;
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
                        value: json!({"trigger": "auto", "afterTokens": 80}),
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
    let f = fixture_family("claude-owner", "claude", script).await;
    let run = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);

    let stored = recovery_events(&f.core, &f.thread);
    let owners: Vec<&Value> = stored
        .iter()
        .filter(|event| event["code"] == "owner_selected")
        .collect();
    assert_eq!(owners.len(), 1, "one owner per generation: {stored:?}");
    assert_eq!(owners[0]["generation"], "session:claude-owner:s-owner");
    assert_eq!(owners[0]["owner"], "native");
    assert_eq!(owners[0]["routeOwner"], "native_auto");
    assert_eq!(owners[0]["routeVersion"], "claude-cli");
    let native: Vec<&Value> = stored
        .iter()
        .filter(|event| event["code"] == "native_compacted")
        .collect();
    assert_eq!(native.len(), 1, "{stored:?}");
    assert_eq!(native[0]["owner"], "native");
    // Slice 2 adds no host trigger: no host action record and no automatic maintenance run.
    assert!(
        !stored.iter().any(|event| event["code"]
            .as_str()
            .is_some_and(|code| code.starts_with("host_compaction"))),
        "{stored:?}"
    );
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 1);
}

#[tokio::test]
async fn duplicate_native_rows_collapse_and_the_next_run_reconciles_once() {
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        tokio::spawn(async move {
            if spec.kind == RunKind::Compact {
                let _ = events.send(EngineEvent::Session("s-dup".into())).await;
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacting".into(),
                            value: json!({"trigger": "manual"}),
                        }
                        .into(),
                    )
                    .await;
                let compacted = json!({"trigger": "manual", "afterTokens": 90});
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
                let _ = events.send(EngineEvent::Session("s-dup".into())).await;
                let _ = events.send(text("hello")).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("claude-dup", "claude", script).await;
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
    let after = f.core.runs.admit(&f.thread, "next", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &after.id).await,
        RunState::Completed
    );

    let stored = recovery_events(&f.core, &f.thread);
    let natives: Vec<&Value> = stored
        .iter()
        .filter(|event| event["code"] == "native_compacted")
        .collect();
    assert_eq!(
        natives.len(),
        1,
        "duplicate provider rows collapse: {stored:?}"
    );
    let reconciled: Vec<&Value> = stored
        .iter()
        .filter(|event| event["code"] == "native_reconciled")
        .collect();
    assert_eq!(
        reconciled.len(),
        1,
        "one reconciliation per episode: {stored:?}"
    );
    assert_eq!(reconciled[0]["episode"], natives[0]["episode"]);
    assert_eq!(reconciled[0]["afterCompaction"], true);
    assert_eq!(reconciled[0]["owner"], "native");
    assert_eq!(reconciled[0]["routeVersion"], "claude-cli");
    let restored: Vec<&str> = reconciled[0]["requiredRestored"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    assert!(restored.contains(&"instructions"), "{restored:?}");
    assert!(restored.contains(&"brief"), "{restored:?}");
    assert!(restored.contains(&"orbyn_context"), "{restored:?}");
    assert_eq!(
        codes(&stored)
            .iter()
            .filter(|code| **code == "native_reconciled")
            .count(),
        1,
        "a later run does not reconcile the same episode again: {stored:?}"
    );
    let parse = |event: &Value| parse_record(event).unwrap();
    assert_eq!(parse(reconciled[0]).code, RecoveryCode::NativeReconciled);
    // The existing context.injection record carries the same required sources on the next run.
    let injection = f
        .core
        .store
        .latest_custom_event(Some(&f.thread), "context.injection", None)
        .unwrap()
        .unwrap()
        .1;
    assert_eq!(injection["after_compaction"], true);
    let required: Vec<&str> = injection["restore"]["required_restored"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    for name in &restored {
        assert!(required.contains(name), "{name} missing from {required:?}");
    }
}

#[tokio::test]
async fn route_change_on_one_generation_writes_the_new_owner_only() {
    let script: Script = Arc::new(|_, _, _| tokio::spawn(async {}));
    let f = fixture_family("claude-arbitrate", "claude", script).await;
    let thread = f.core.store.thread(&f.thread).unwrap();
    let generation = "session:claude-arbitrate:s-1";
    let host = CompactionRoute::host_triggered("kiro-extension");
    let native = CompactionRoute::native_auto("claude-cli");
    assert!(ensure_owner_selected(&f.core.store, &thread, None, generation, &host).unwrap());
    // Same generation, same owner: no duplicate record.
    assert!(!ensure_owner_selected(&f.core.store, &thread, None, generation, &host).unwrap());
    // Same generation, route owner/version changed: record the new one owner.
    assert!(ensure_owner_selected(&f.core.store, &thread, None, generation, &native).unwrap());
    assert!(!ensure_owner_selected(&f.core.store, &thread, None, generation, &native).unwrap());
    let stored = recovery_events(&f.core, &f.thread);
    let records = read_records(&f.core.store.events_after(&f.thread, 0, 500).unwrap());
    assert_eq!(records.len(), 2, "{stored:?}");
    assert_eq!(records[0].owner, OwnerLabel::Host);
    assert_eq!(records[1].owner, OwnerLabel::Native);
    assert_eq!(records[0].generation, generation);
    assert_eq!(records[1].generation, generation);
    assert_eq!(
        generation_owner(&f.core.store, &f.thread, generation),
        Some(OwnerLabel::Native)
    );
    // The closed read model parses the newest record and reports the latest owner.
    let summary = read_summary(&f.core.store.events_after(&f.thread, 0, 500).unwrap())
        .expect("closed recovery summary");
    assert_eq!(summary.code, RecoveryCode::OwnerSelected);
    assert_eq!(summary.owner, OwnerLabel::Native);
    assert_eq!(summary.generation, generation);
    assert_eq!(summary.route_version, "claude-cli");
    assert!(summary.checkpoint_id.is_none());
    assert!(summary.required_restored.is_empty());
}

#[test]
fn route_reduction_and_missing_required_sources_are_closed_and_honest() {
    let native = CompactionRoute::native_auto("claude-cli");
    let host = CompactionRoute::host_triggered("kiro-extension");
    let unsupported = CompactionRoute::unsupported();
    assert!(drops_compaction_capability(&native, &unsupported));
    assert!(drops_compaction_capability(&host, &unsupported));
    assert!(!drops_compaction_capability(&unsupported, &unsupported));
    assert!(!drops_compaction_capability(&native, &host));

    let injection = json!({
        "restore": {"required_restored": ["instructions", "brief", "orbyn_context", "recorded_context"]},
        "sources": [
            {"kind": "instruction", "state": "available"},
            {"name": "orbyn_context", "included": true}
        ],
    });
    // Previously available instructions disappearing makes the source honestly unavailable;
    // a missing brief and recorded context are named too.
    let previous =
        json!({"instructions": {"state": [{"path": "AGENTS.md", "evidence": "available"}]}});
    assert_eq!(
        required_sources_unavailable(&injection, Some(&previous)),
        vec!["brief", "recorded_context"]
    );
    let gone = json!({
        "restore": {"required_restored": ["instructions"]},
        "sources": [{"kind": "instruction", "state": "omitted"}],
    });
    assert_eq!(
        required_sources_unavailable(&gone, Some(&previous)),
        vec!["instructions"]
    );
    // With no earlier instruction source, "instructions" is not invented as unavailable.
    assert!(required_sources_unavailable(&gone, None).is_empty());
}

/// H1 regression: a manual compaction record followed by its native terminal must keep one
/// `owner_selected` for the generation/route even though the manual record carries `owner: manual`.
#[tokio::test]
async fn manual_compaction_then_terminal_keeps_one_owner_selected() {
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-manual".into())).await;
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
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacted".into(),
                            value: json!({"trigger": "manual", "afterTokens": 70}),
                        }
                        .into(),
                    )
                    .await;
            } else {
                let _ = events.send(text("hello")).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("claude-manual", "claude", script).await;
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
        "no duplicate owner_selected after the manual record: {stored:?}"
    );
    assert_eq!(stored[0]["generation"], "session:claude-manual:s-manual");
    assert_eq!(stored[1]["generation"], "session:claude-manual:s-manual");
    assert_eq!(stored[2]["generation"], "session:claude-manual:s-manual");
    assert_eq!(stored[0]["owner"], "native");
    assert_eq!(stored[1]["owner"], "manual");
    assert_eq!(stored[2]["owner"], "native");
}

/// H1 regression: a manual failure (owner: manual) followed by a native terminal in the same
/// generation must not re-emit `owner_selected` on either the manual or the native observation.
#[tokio::test]
async fn manual_compaction_failure_then_native_terminal_keeps_one_owner_selected() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let script: Script = {
        let calls = Arc::clone(&calls);
        Arc::new(move |spec: RunSpec, events, _| {
            let run_index = calls.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = events
                    .send(EngineEvent::Session("s-fail-native".into()))
                    .await;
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
                    let _ = events
                        .send(
                            AgUiEvent::Custom {
                                name: "context.compaction_failed".into(),
                                value: json!({"trigger": "manual", "message": "boom"}),
                            }
                            .into(),
                        )
                        .await;
                } else if run_index > 0 {
                    // The next normal turn observes a provider-native auto compaction.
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
                                value: json!({"trigger": "auto", "afterTokens": 75}),
                            }
                            .into(),
                        )
                        .await;
                    let _ = events.send(text("after")).await;
                } else {
                    let _ = events.send(text("hello")).await;
                }
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture_family("claude-fail-native", "claude", script).await;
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
    let next = f.core.runs.admit(&f.thread, "next", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &next.id).await, RunState::Completed);

    let stored = recovery_events(&f.core, &f.thread);
    assert_eq!(
        codes(&stored),
        vec![
            "owner_selected",
            "manual_compaction_recorded",
            "manual_compaction_failed",
            "native_compacted"
        ],
        "no duplicate owner_selected after the manual failure: {stored:?}"
    );
    assert_eq!(
        stored
            .iter()
            .filter(|event| event["code"] == "owner_selected")
            .count(),
        1
    );
    assert_eq!(stored[2]["owner"], "manual");
    assert_eq!(stored[3]["owner"], "native");
}

/// H1 regression over a fresh session: each generation (old session, provisional fresh, new
/// session) gets one owner_selected, with manual and terminal records never duplicating it.
#[tokio::test]
async fn fresh_manual_compaction_then_terminal_records_each_generation_once() {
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
            } else {
                let _ = events.send(EngineEvent::Session("s-old".into())).await;
                let _ = events.send(text("hello")).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("claude-fresh-manual", "claude", script).await;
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
        "one owner_selected per generation: {stored:?}"
    );
    let fresh_generation = format!("fresh:claude-fresh-manual:{}", compact.id);
    let generations: Vec<&str> = stored
        .iter()
        .filter(|event| event["code"] == "owner_selected")
        .map(|event| event["generation"].as_str().unwrap())
        .collect();
    assert_eq!(
        generations,
        vec![
            "session:claude-fresh-manual:s-old",
            fresh_generation.as_str(),
            "session:claude-fresh-manual:s-new"
        ]
    );
    assert_eq!(stored[2]["owner"], "manual");
    assert_eq!(stored[3]["owner"], "native");
    assert_eq!(stored[4]["owner"], "native");
}
