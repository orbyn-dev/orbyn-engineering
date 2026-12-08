//! Compaction admission, steering, usage separation, and lifecycle event tests.

use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

use orbyn_contracts::{SteerResult, SteerState, ThreadUsage};

use super::*;
use crate::CoreError;

fn thread_custom_events(core: &Core, thread_id: &str, name: &str) -> Vec<Value> {
    core.store
        .events_after(thread_id, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|record| match record.event {
            AgUiEvent::Custom {
                name: event_name,
                value,
            } if event_name == name => Some(value),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn usage_event_broadcasts_custom_usage_and_carries_context_window() {
    let turn = Arc::new(AtomicUsize::new(0));
    let turn_counter = turn.clone();
    let script: Script = Arc::new(move |_, events, _| {
        let n = turn_counter.fetch_add(1, AtomicOrdering::SeqCst);
        tokio::spawn(async move {
            let usage = if n == 0 {
                ThreadUsage {
                    total_tokens: Some(1_000),
                    context_window: Some(200_000),
                    raw: json!({ "input_tokens": 800, "output_tokens": 200 }),
                }
            } else {
                ThreadUsage {
                    total_tokens: Some(1_500),
                    context_window: None,
                    raw: json!({ "input_tokens": 1_200, "output_tokens": 300 }),
                }
            };
            let _ = events.send(EngineEvent::Usage(usage)).await;
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;

    let r1 = f.core.runs.admit(&f.thread, "first", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r1.id).await, RunState::Completed);

    let r2 = f.core.runs.admit(&f.thread, "second", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r2.id).await, RunState::Completed);

    let stored = f.core.store.usage(&f.thread).unwrap().unwrap();
    assert_eq!(stored.total_tokens, Some(1_500));
    assert_eq!(stored.context_window, Some(200_000));

    let usage_events = thread_custom_events(&f.core, &f.thread, "usage");
    assert_eq!(usage_events.len(), 2, "{usage_events:?}");
    assert_eq!(usage_events[0]["context_window"], 200_000);
    assert_eq!(usage_events[1]["total_tokens"], 1_500);
    assert_eq!(usage_events[1]["context_window"], 200_000);
}

#[tokio::test]
async fn context_compacted_updates_thread_usage_and_preserves_run_billing() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::<RunSpec>::new()));
    let seen_ref = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        seen_ref.lock().unwrap().push(spec.clone());
        tokio::spawn(async move {
            if spec.kind == RunKind::Compact {
                // Driver-emitted duplicate `context.compacting` must be deduplicated.
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacting".into(),
                            value: json!({ "trigger": "manual" }),
                        }
                        .into(),
                    )
                    .await;
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacted".into(),
                            value: json!({ "trigger": "manual", "afterTokens": 350 }),
                        }
                        .into(),
                    )
                    .await;
                // Post-compaction non-snapshot billing summary goes to runs.usage only,
                // while propagating its context_window onto threads.usage.
                let _ = events
                    .send(EngineEvent::Usage(ThreadUsage {
                        total_tokens: Some(400),
                        context_window: Some(250_000),
                        raw: json!({ "input_tokens": 300, "output_tokens": 100 }),
                    }))
                    .await;
            } else {
                let _ = events
                    .send(EngineEvent::Usage(ThreadUsage {
                        total_tokens: Some(1_200),
                        context_window: Some(200_000),
                        raw: json!({ "input_tokens": 1_000, "output_tokens": 200 }),
                    }))
                    .await;
                let _ = events.send(text("hi")).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;

    let r1 = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r1.id).await, RunState::Completed);

    let r2 = f
        .core
        .runs
        .admit(&f.thread, "/compact keep errors", "t")
        .unwrap();
    assert_eq!(until_terminal(&f.core, &r2.id).await, RunState::Completed);

    let specs = seen.lock().unwrap();
    assert_eq!(specs[1].kind, RunKind::Compact);
    assert_eq!(
        RunKind::compact_instructions(&specs[1].user_prompt),
        Some("keep errors")
    );

    let thread_usage = f.core.store.usage(&f.thread).unwrap().unwrap();
    assert_eq!(thread_usage.total_tokens, Some(350));
    assert_eq!(thread_usage.context_window, Some(250_000));
    assert_eq!(thread_usage.raw["compacted"], true);
    assert_eq!(thread_usage.raw["afterTokens"], 350);

    let cumulative = f.core.store.thread_cumulative_tokens(&f.thread).unwrap();
    assert_eq!(cumulative.tokens_total, Some(1_600));

    let compacting = thread_custom_events(&f.core, &f.thread, "context.compacting");
    assert_eq!(compacting.len(), 1, "duplicate compacting skipped");
    let compacted = thread_custom_events(&f.core, &f.thread, "context.compacted");
    assert_eq!(compacted.len(), 1);
    let usage_events = thread_custom_events(&f.core, &f.thread, "usage");
    assert_eq!(usage_events.last().unwrap()["total_tokens"], 350);
    assert_eq!(usage_events.last().unwrap()["context_window"], 250_000);
}

#[tokio::test]
async fn silent_compact_and_after_tokens_none_clear_thread_usage_while_keeping_billing() {
    let mode = Arc::new(AtomicUsize::new(0));
    let mode_ref = mode.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        let m = mode_ref.load(AtomicOrdering::SeqCst);
        tokio::spawn(async move {
            if spec.kind != RunKind::Compact {
                let _ = events
                    .send(EngineEvent::Usage(ThreadUsage {
                        total_tokens: Some(1_000),
                        context_window: Some(200_000),
                        raw: json!({ "input_tokens": 900, "output_tokens": 100 }),
                    }))
                    .await;
                let _ = events.send(text("ok")).await;
            } else if m == 1 {
                // `context.compacted` without `afterTokens`, followed by billing usage.
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacted".into(),
                            value: json!({ "trigger": "manual" }),
                        }
                        .into(),
                    )
                    .await;
                let _ = events
                    .send(EngineEvent::Usage(ThreadUsage {
                        total_tokens: Some(250),
                        context_window: Some(200_000),
                        raw: json!({ "input_tokens": 200, "output_tokens": 50 }),
                    }))
                    .await;
            }
            // When `m == 2`, driver finishes silently without `context.compacted`.
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;

    let r1 = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r1.id).await, RunState::Completed);

    mode.store(1, AtomicOrdering::SeqCst);
    let r2 = f.core.runs.admit(&f.thread, "/compact", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r2.id).await, RunState::Completed);
    assert_eq!(f.core.store.usage(&f.thread).unwrap(), None);
    assert_eq!(
        f.core
            .store
            .thread_cumulative_tokens(&f.thread)
            .unwrap()
            .tokens_total,
        Some(1_250)
    );

    // Seed usage again, then test silent compact completion.
    let r3 = f.core.runs.admit(&f.thread, "more work", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r3.id).await, RunState::Completed);
    assert!(f.core.store.usage(&f.thread).unwrap().is_some());

    mode.store(2, AtomicOrdering::SeqCst);
    let r4 = f.core.runs.admit(&f.thread, "/compact", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r4.id).await, RunState::Completed);
    assert_eq!(f.core.store.usage(&f.thread).unwrap(), None);
    let compacted = thread_custom_events(&f.core, &f.thread, "context.compacted");
    assert_eq!(compacted.len(), 2, "{compacted:?}");
    let usage_events = thread_custom_events(&f.core, &f.thread, "usage");
    assert_eq!(usage_events.last(), Some(&Value::Null));
}

#[tokio::test]
async fn post_compaction_context_snapshot_updates_thread_usage() {
    let script: Script = Arc::new(|spec: RunSpec, events, _| {
        tokio::spawn(async move {
            if spec.kind == RunKind::Compact {
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacted".into(),
                            value: json!({ "trigger": "manual", "afterTokens": 350 }),
                        }
                        .into(),
                    )
                    .await;
                let _ = events
                    .send(EngineEvent::Usage(ThreadUsage {
                        total_tokens: Some(410),
                        context_window: Some(200_000),
                        raw: json!({ "used": 410, "size": 200_000 }),
                    }))
                    .await;
            } else {
                let _ = events.send(text("hi")).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;
    let r1 = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r1.id).await, RunState::Completed);

    let r2 = f.core.runs.admit(&f.thread, "/compact", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r2.id).await, RunState::Completed);

    let usage = f.core.store.usage(&f.thread).unwrap().unwrap();
    assert_eq!(usage.total_tokens, Some(410));
    assert_eq!(usage.context_window, Some(200_000));
}

#[tokio::test]
async fn steer_compact_is_rejected_and_steering_active_compact_queues_followup() {
    let release = Arc::new(tokio::sync::Notify::new());
    let release_ref = release.clone();
    let steer_log = Arc::new(std::sync::Mutex::new(Vec::<SteerMessage>::new()));
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        let release = release_ref.clone();
        tokio::spawn(async move {
            if spec.user_prompt == "hang-turn" {
                release.notified().await;
                let _ = events.send(text("done")).await;
            } else if spec.kind == RunKind::Compact {
                release.notified().await;
            } else {
                let _ = events.send(text("done")).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_steering(
        script,
        "echo updated",
        Duration::from_secs(30),
        None,
        capabilities(),
        false,
        Some(steer_log.clone()),
    )
    .await;

    // Steering `/compact` into a running turn is rejected.
    let r1 = f.core.runs.admit(&f.thread, "hang-turn", "t").unwrap();
    until_state(&f.core, &r1.id, RunState::Running).await;
    let err = f.core.runs.steer(&f.thread, None, "/compact").unwrap_err();
    assert!(
        matches!(err, CoreError::Invalid(ref msg) if msg.contains("Wait for the current run")),
        "{err:?}"
    );
    release.notify_one();
    assert_eq!(until_terminal(&f.core, &r1.id).await, RunState::Completed);

    // During an active `/compact`, `steer_live` returns false and `steer` queues instead of injecting.
    let r2 = f.core.runs.admit(&f.thread, "/compact", "t").unwrap();
    until_state(&f.core, &r2.id, RunState::Running).await;
    assert!(
        !f.core
            .runs
            .steer_live(&f.thread, "live note", "crew", |_| {})
            .unwrap()
    );
    let SteerResult {
        state,
        queued_message_id,
        ..
    } = f
        .core
        .runs
        .steer(&f.thread, Some("s-follow"), "follow up")
        .unwrap();
    assert_eq!(state, SteerState::Queued);
    assert!(queued_message_id.is_some());
    assert!(steer_log.lock().unwrap().is_empty());

    release.notify_one();
    assert_eq!(until_terminal(&f.core, &r2.id).await, RunState::Completed);

    // Wait for the queued follow-up turn to finish.
    for _ in 0..2000 {
        let t = f.core.store.thread(&f.thread).unwrap();
        if t.active_run.is_none() && f.core.store.list_queue(&f.thread).unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert!(f.core.store.list_queue(&f.thread).unwrap().is_empty());
    assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 3);
}

#[tokio::test]
async fn failed_compact_emits_compaction_failed_without_resetting_thread_usage() {
    let script: Script = Arc::new(|spec: RunSpec, events, _| {
        tokio::spawn(async move {
            if spec.kind == RunKind::Compact {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Failed(
                        "compaction boom".into(),
                    )))
                    .await;
            } else {
                let _ = events
                    .send(EngineEvent::Usage(ThreadUsage {
                        total_tokens: Some(900),
                        context_window: Some(100_000),
                        raw: json!({ "input_tokens": 800, "output_tokens": 100 }),
                    }))
                    .await;
                let _ = events.send(text("ok")).await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            }
        })
    });
    let f = fixture(script).await;

    let r1 = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r1.id).await, RunState::Completed);

    let r2 = f.core.runs.admit(&f.thread, "/compact", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r2.id).await, RunState::Failed);

    let failed = thread_custom_events(&f.core, &f.thread, "context.compaction_failed");
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0]["trigger"], "manual");
    assert_eq!(failed[0]["message"], "compaction boom");
    assert_eq!(failed[0]["cancelled"], false);

    let usage = f.core.store.usage(&f.thread).unwrap().unwrap();
    assert_eq!(usage.total_tokens, Some(900));
    assert_eq!(usage.context_window, Some(100_000));
}

#[tokio::test]
async fn compact_validation_rejects_fx_and_empty_history_and_allows_queued_behind_turn() {
    let f = fixture(finished()).await;
    let project = f.core.store.thread(&f.thread).unwrap().project_id;
    let cwd = f.core.store.thread(&f.thread).unwrap().cwd;

    // Empty thread rejects both `admit` and `enqueue` for `/compact`.
    assert!(matches!(
        f.core.runs.admit(&f.thread, "/compact", "t"),
        Err(CoreError::Invalid(ref msg)) if msg.contains("Start a conversation")
    ));
    assert!(matches!(
        f.core.runs.enqueue(&f.thread, "/compact", &[]),
        Err(CoreError::Invalid(ref msg)) if msg.contains("Start a conversation")
    ));

    // When a non-compact item is already queued ahead of it, `enqueue` allows `/compact` behind it.
    f.core
        .store
        .enqueue(
            &f.thread,
            "first turn",
            &[],
            &orbyn_contracts::ModelSelection::default(),
        )
        .unwrap();
    let queued_compact = f.core.runs.enqueue(&f.thread, "/compact", &[]).unwrap();
    assert_eq!(queued_compact.prompt, "/compact");
    for _ in 0..2000 {
        let t = f.core.store.thread(&f.thread).unwrap();
        if t.active_run.is_none() && f.core.store.list_queue(&f.thread).unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }

    // `fx` and instances of `fx` reject `/compact` as Unsupported even when history exists.
    f.core
        .store
        .save_custom_engine(
            &orbyn_contracts::CustomEngine {
                id: "fx".into(),
                name: "fx".into(),
                tier: EngineTier::Acp,
                target: "/nonexistent/fx".into(),
                args: Vec::new(),
            },
            "t",
        )
        .unwrap();
    let instances = vec![orbyn_contracts::ProviderInstance {
        id: "fx-inst".into(),
        driver: "fx".into(),
        name: Some("FX Inst".into()),
        accent: None,
        enabled: true,
        program: Some("/nonexistent/fx-inst".into()),
        args: Vec::new(),
        auto_compact_window: None,
    }];
    f.core
        .store
        .set_setting(
            "pref:provider_instances",
            &serde_json::to_string(&instances).unwrap(),
        )
        .unwrap();

    for engine in ["fx", "fx-inst"] {
        let tid = f
            .core
            .store
            .create_thread(crate::store::NewThread {
                project_id: project.clone(),
                title: engine.into(),
                engine: engine.into(),
                model: None,
                cwd: cwd.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap()
            .id;
        let err = f.core.runs.admit(&tid, "/compact", "t").unwrap_err();
        assert!(
            matches!(err, CoreError::Unsupported(_)),
            "{engine}: {err:?}"
        );
        let err = f.core.runs.enqueue(&tid, "/compact", &[]).unwrap_err();
        assert!(
            matches!(err, CoreError::Unsupported(_)),
            "{engine}: {err:?}"
        );
    }
}

#[tokio::test]
async fn mid_turn_auto_compaction_preserves_cumulative_billing_and_updates_thread_usage() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::Custom {
                        name: "context.compacted".into(),
                        value: json!({
                            "trigger": "auto",
                            "beforeTokens": 160_000,
                            "afterTokens": 12_000,
                        }),
                    }
                    .into(),
                )
                .await;
            let _ = events.send(text("Continuing.")).await;
            // Cumulative turn billing total emitted first on `result`.
            let _ = events
                .send(EngineEvent::Usage(ThreadUsage {
                    total_tokens: Some(180_000),
                    context_window: Some(1_000_000),
                    raw: json!({ "input_tokens": 175_000, "output_tokens": 5_000 }),
                }))
                .await;
            // Trailing compacted context snapshot emitted second.
            let _ = events
                .send(EngineEvent::Usage(ThreadUsage {
                    total_tokens: Some(15_210),
                    context_window: Some(1_000_000),
                    raw: json!({ "compacted": true, "afterTokens": 15_210 }),
                }))
                .await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;

    let run = f.core.runs.admit(&f.thread, "keep going", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);

    let cumulative = f.core.store.thread_cumulative_tokens(&f.thread).unwrap();
    assert_eq!(cumulative.tokens_total, Some(180_000));

    let thread_usage = f.core.store.usage(&f.thread).unwrap().unwrap();
    assert_eq!(thread_usage.total_tokens, Some(15_210));
    assert_eq!(thread_usage.context_window, Some(1_000_000));
    assert_eq!(thread_usage.raw["compacted"], true);
    assert_eq!(thread_usage.raw["afterTokens"], 15_210);

    let usage_events = thread_custom_events(&f.core, &f.thread, "usage");
    assert_eq!(usage_events.last().unwrap()["total_tokens"], 15_210);
    assert_eq!(usage_events.last().unwrap()["context_window"], 1_000_000);
}

#[tokio::test]
async fn pi_compacted_snapshot_does_not_inflate_cumulative_tokens() {
    let turn = Arc::new(AtomicUsize::new(0));
    let turn_counter = turn.clone();
    let script: Script = Arc::new(move |spec, events, _| {
        let n = turn_counter.fetch_add(1, AtomicOrdering::SeqCst);
        tokio::spawn(async move {
            if n == 0 {
                let _ = events
                    .send(EngineEvent::Usage(ThreadUsage {
                        total_tokens: Some(1_000),
                        context_window: Some(200_000),
                        raw: json!({ "input_tokens": 900, "output_tokens": 100 }),
                    }))
                    .await;
                let _ = events.send(text("ok")).await;
            } else {
                assert_eq!(spec.kind, RunKind::Compact);
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacted".into(),
                            value: json!({ "trigger": "manual" }),
                        }
                        .into(),
                    )
                    .await;
                let _ = events
                    .send(EngineEvent::Usage(ThreadUsage {
                        total_tokens: Some(320),
                        context_window: None,
                        raw: json!({
                            "compacted": true,
                            "totalTokens": 320,
                            "contextWindow": 200_000,
                        }),
                    }))
                    .await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;

    let r1 = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r1.id).await, RunState::Completed);

    let r2 = f.core.runs.admit(&f.thread, "/compact", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r2.id).await, RunState::Completed);

    let cumulative = f.core.store.thread_cumulative_tokens(&f.thread).unwrap();
    assert_eq!(cumulative.tokens_total, Some(1_000));

    let thread_usage = f.core.store.usage(&f.thread).unwrap().unwrap();
    assert_eq!(thread_usage.total_tokens, Some(320));
    assert_eq!(thread_usage.context_window, Some(200_000));
    assert_eq!(thread_usage.raw["compacted"], true);
}

#[tokio::test]
async fn compact_validation_rejects_agui_and_terminal_tiers() {
    let f = fixture(finished()).await;
    let thread = f.core.store.thread(&f.thread).unwrap();
    let project = thread.project_id;
    let cwd = thread.cwd;

    for (id, tier, target) in [
        ("custom-agui", EngineTier::Agui, "http://127.0.0.1:9999"),
        ("custom-term", EngineTier::Terminal, "/nonexistent/term"),
    ] {
        f.core
            .store
            .save_custom_engine(
                &orbyn_contracts::CustomEngine {
                    id: id.into(),
                    name: id.into(),
                    tier,
                    target: target.into(),
                    args: Vec::new(),
                },
                "t",
            )
            .unwrap();
        let tid = f
            .core
            .store
            .create_thread(crate::store::NewThread {
                project_id: project.clone(),
                title: id.into(),
                engine: id.into(),
                model: None,
                cwd: cwd.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap()
            .id;
        let err = f.core.runs.admit(&tid, "/compact", "t").unwrap_err();
        assert!(
            matches!(err, CoreError::Unsupported(ref msg) if msg.contains("does not support /compact")),
            "{id}: {err:?}"
        );
        let err = f.core.runs.enqueue(&tid, "/compact", &[]).unwrap_err();
        assert!(
            matches!(err, CoreError::Unsupported(ref msg) if msg.contains("does not support /compact")),
            "{id}: {err:?}"
        );
    }
}
