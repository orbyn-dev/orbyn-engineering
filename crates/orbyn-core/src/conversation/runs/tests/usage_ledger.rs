//! Live run usage: the turn pump records request-level rows for engine events, so a run has the
//! same identity, canonical counters and cost evidence as an imported request. The driver is the
//! scripted in-process one; payloads are fixtures and no provider is contacted.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

use crate::store::NewThread;
use orbyn_contracts::{CreateThread, ThreadUsage};

use super::*;

fn usage(raw: Value) -> EngineEvent {
    EngineEvent::Usage(ThreadUsage {
        total_tokens: None,
        context_window: None,
        raw,
    })
}

async fn thread_with_model(f: &Fixture, model: &str) -> String {
    let parent = f.core.store.thread(&f.thread).unwrap();
    f.core
        .create_thread(CreateThread {
            project_id: Some(parent.project_id),
            engine: parent.engine,
            model: Some(model.to_owned()),
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: Default::default(),
            branch_name_seed: None,
        })
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn live_claude_run_records_one_request_with_the_resolved_model() {
    let script: Script = Arc::new(move |_spec, events, _| {
        tokio::spawn(async move {
            let raw = json!({
                "input_tokens": 300,
                "output_tokens": 200,
                "cache_read_input_tokens": 600,
                "cache_creation_input_tokens": 100,
                "service_tier": "standard"
            });
            // A repeated terminal frame is the same reading, not another request.
            let _ = events.send(usage(raw.clone())).await;
            let _ = events.send(usage(raw)).await;
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("claude-script", "claude", script).await;
    f.core.usage.set_skip_local_files(true);
    let project = f.core.store.thread(&f.thread).unwrap().project_id;
    let thread = thread_with_model(&f, "claude-sonnet-4-5").await;
    let run = f.core.runs.admit(&thread, "hi", "t").unwrap();
    let state = until_terminal(&f.core, &run.id).await;
    assert_eq!(
        state,
        RunState::Completed,
        "{:?}",
        f.core.store.run(&run.id).unwrap().error
    );

    let rows = f.core.store.effective_usage_requests(None).unwrap();
    assert_eq!(
        rows.len(),
        1,
        "the repeated final frame is counted once: {rows:?}"
    );
    let row = &rows[0];
    assert_eq!(row.account, "claude-script");
    assert_eq!(row.harness, "claude");
    assert_eq!(row.workspace.as_deref(), Some(project.as_str()));
    assert_eq!(row.run.as_deref(), Some(run.id.as_str()));
    assert_eq!(
        row.model.as_deref(),
        Some("claude-sonnet-4-5"),
        "the model resolved at run start is captured; the usage block names none"
    );
    assert_eq!(row.tier, "standard");
    assert_eq!(row.input_tokens, Some(300));
    assert_eq!(row.cache_read_tokens, Some(600));
    assert_eq!(row.cache_write_tokens, Some(100));
    assert_eq!(row.output_tokens, Some(200));
    assert_eq!(row.total_tokens, Some(1200));
    assert_eq!(row.semantics, "increment");
    assert_eq!(row.evidence, "provider_response");
    assert_eq!(row.activity, "user");
    // A synthetic engine instance is its own account, not the family's default local account.
    assert_eq!(row.overlap, "none");
    assert_eq!(row.evidence, "provider_response");
    assert_eq!(
        f.core
            .store
            .run_usage_context(&run.id)
            .unwrap()
            .unwrap()
            .model
            .as_deref(),
        Some("claude-sonnet-4-5")
    );
    // The run's legacy usage is not counted a second time now that request rows exist.
    assert!(f.core.store.run_usage_totals(None).unwrap().is_empty());

    // With no local history entry for the day, the stored request is counted and the report
    // says why, instead of dropping the call as already counted by history.
    let settings = crate::store::default_settings();
    let report = f
        .core
        .usage
        .report(Some(&f.core.store), &settings, None)
        .await
        .unwrap();
    let engine = report
        .engines
        .iter()
        .find(|engine| engine.engine == "claude")
        .unwrap();
    assert_eq!(engine.days.iter().map(|day| day.tokens).sum::<u64>(), 1200);
    assert!(engine.contributions.is_empty());
    let page = f
        .core
        .usage
        .request_page(&f.core.store, &settings, None, None, None)
        .unwrap();
    assert_eq!(page.requests.len(), 1);
    assert_eq!(page.requests[0].model.as_deref(), Some("claude-sonnet-4-5"));
    assert!(page.requests[0].billable);
}

#[tokio::test]
async fn live_codex_cumulative_snapshots_collapse_across_attempts() {
    let run_index = Arc::new(AtomicUsize::new(0));
    let counter = run_index.clone();
    let script: Script = Arc::new(move |_spec, events, _| {
        let n = counter.fetch_add(1, AtomicOrdering::SeqCst);
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("shared".into())).await;
            let snapshot = |total: u64| {
                usage(json!({
                    "total": {
                        "inputTokens": total,
                        "cachedInputTokens": 0,
                        "outputTokens": 0,
                        "totalTokens": total
                    },
                    "modelContextWindow": 200_000
                }))
            };
            if n == 0 {
                for total in [100u64, 140, 140] {
                    let _ = events.send(snapshot(total)).await;
                }
            } else {
                // A new attempt reports its own running total: 160, not 140 + 20 twice.
                let _ = events.send(snapshot(160)).await;
            }
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("codex-script", "codex", script).await;
    f.core.usage.set_skip_local_files(true);
    let thread = thread_with_model(&f, "gpt-5-codex").await;
    for _ in 0..2 {
        let run = f.core.runs.admit(&thread, "hi", "t").unwrap();
        let state = until_terminal(&f.core, &run.id).await;
        assert_eq!(
            state,
            RunState::Completed,
            "{:?}",
            f.core.store.run(&run.id).unwrap().error
        );
    }

    let rows = f.core.store.effective_usage_requests(None).unwrap();
    assert_eq!(
        rows.len(),
        1,
        "snapshots across both attempts collapse to the latest reading: {rows:?}"
    );
    assert_eq!(rows[0].total_tokens, Some(160));
    assert_eq!(rows[0].semantics, "cumulative");
    assert_eq!(rows[0].evidence, "stream_final");
    assert_eq!(rows[0].model.as_deref(), Some("gpt-5-codex"));

    let report = f
        .core
        .usage
        .report(Some(&f.core.store), &crate::store::default_settings(), None)
        .await
        .unwrap();
    let engine = report
        .engines
        .iter()
        .find(|engine| engine.engine == "codex")
        .unwrap();
    assert_eq!(engine.days.iter().map(|day| day.tokens).sum::<u64>(), 160);
    assert!(f.core.store.run_usage_totals(None).unwrap().is_empty());
}

#[tokio::test]
async fn live_worker_request_links_under_its_parent_and_stays_a_distinct_call() {
    let amounts: Arc<std::sync::Mutex<BTreeMap<String, u64>>> =
        Arc::new(std::sync::Mutex::new(BTreeMap::new()));
    let script_amounts = amounts.clone();
    let script: Script = Arc::new(move |spec, events, _| {
        let tokens = script_amounts
            .lock()
            .unwrap()
            .get(&spec.thread_id)
            .copied()
            .unwrap_or(0);
        tokio::spawn(async move {
            let _ = events
                .send(usage(json!({ "inputTokens": tokens, "outputTokens": 0 })))
                .await;
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("acme-script", "acme", script).await;
    f.core.usage.set_skip_local_files(true);
    let parent = thread_with_model(&f, "acme-model").await;
    let parent_thread = f.core.store.thread(&parent).unwrap();
    let project = parent_thread.project_id.clone();
    let worker = f
        .core
        .store
        .create_thread(NewThread {
            project_id: project.clone(),
            title: "worker".into(),
            engine: "acme-script".into(),
            model: Some("acme-model".into()),
            cwd: parent_thread.cwd.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.clone()),
            relation: Some("crew_worker".into()),
            scratch: false,
        })
        .unwrap();
    amounts.lock().unwrap().insert(parent.clone(), 1000);
    amounts.lock().unwrap().insert(worker.id.clone(), 300);

    // The worker finishes first: its parent has no request row yet.
    let worker_run = f.core.runs.admit(&worker.id, "work", "t").unwrap();
    let worker_state = until_terminal(&f.core, &worker_run.id).await;
    assert_eq!(
        worker_state,
        RunState::Completed,
        "{:?}",
        f.core.store.run(&worker_run.id).unwrap().error
    );
    let before_parent = f.core.store.effective_usage_requests(None).unwrap();
    assert_eq!(before_parent.len(), 1);
    assert!(before_parent[0].parent_key.is_none());

    // The parent's request adopts the earlier worker row.
    let parent_run = f.core.runs.admit(&parent, "lead", "t").unwrap();
    let parent_state = until_terminal(&f.core, &parent_run.id).await;
    assert_eq!(
        parent_state,
        RunState::Completed,
        "{:?}",
        f.core.store.run(&parent_run.id).unwrap().error
    );
    let rows = f.core.store.effective_usage_requests(None).unwrap();
    assert_eq!(rows.len(), 2);
    let parent_row = rows
        .iter()
        .find(|row| row.run.as_deref() == Some(parent_run.id.as_str()))
        .unwrap();
    let worker_row = rows
        .iter()
        .find(|row| row.run.as_deref() == Some(worker_run.id.as_str()))
        .unwrap();
    assert_eq!(parent_row.total_tokens, Some(1000));
    assert_eq!(worker_row.total_tokens, Some(300));
    assert_eq!(
        worker_row.parent_key.as_deref(),
        Some(parent_row.request_key.as_str())
    );
    assert_eq!(parent_row.parent_key, None);
    // The worker is a separate request: neither row claims inclusion, so both are counted.
    assert_eq!(parent_row.overlap, "none");
    assert_eq!(worker_row.overlap, "none");

    let report = f
        .core
        .usage
        .report(Some(&f.core.store), &crate::store::default_settings(), None)
        .await
        .unwrap();
    let engine = report
        .engines
        .iter()
        .find(|engine| engine.engine == "acme")
        .unwrap();
    assert_eq!(engine.days.iter().map(|day| day.tokens).sum::<u64>(), 1300);
    assert!(engine.contributions.is_empty());
    assert!(
        engine
            .coverage
            .iter()
            .all(|note| !note.contains("unreconciled"))
    );
}

#[tokio::test]
async fn failed_run_keeps_supplied_usage_and_records_nothing_without_any() {
    let run_index = Arc::new(AtomicUsize::new(0));
    let counter = run_index.clone();
    let script: Script = Arc::new(move |_spec, events, _| {
        let n = counter.fetch_add(1, AtomicOrdering::SeqCst);
        tokio::spawn(async move {
            if n == 0 {
                let _ = events
                    .send(usage(json!({ "inputTokens": 500, "outputTokens": 0 })))
                    .await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Failed("boom".into())))
                .await;
        })
    });
    let f = fixture_family("acme-script", "acme", script).await;
    let thread = thread_with_model(&f, "acme-model").await;
    let first = f.core.runs.admit(&thread, "one", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &first.id).await, RunState::Failed);
    let second = f.core.runs.admit(&thread, "two", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &second.id).await, RunState::Failed);

    let rows = f.core.store.effective_usage_requests(None).unwrap();
    assert_eq!(
        rows.len(),
        1,
        "only the failed call that supplied usage is recorded: {rows:?}"
    );
    assert_eq!(rows[0].run.as_deref(), Some(first.id.as_str()));
    assert_eq!(rows[0].total_tokens, Some(500));
    assert!(f.core.store.run_usage_totals(None).unwrap().is_empty());
}

#[tokio::test]
async fn context_usage_update_stays_on_thread_while_billable_result_records_in_run_and_ledger() {
    let script: Script = Arc::new(move |_spec, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(EngineEvent::Usage(ThreadUsage {
                    total_tokens: Some(1500),
                    context_window: Some(100_000),
                    raw: json!({
                        "sessionUpdate": "usage_update",
                        "used": 1500,
                        "size": 100_000
                    }),
                }))
                .await;
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Usage(ThreadUsage {
                    total_tokens: Some(10_110),
                    context_window: None,
                    raw: json!({
                        "inputTokens": 9999,
                        "outputTokens": 111
                    }),
                }))
                .await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("acp-script", "acp", script).await;
    f.core.usage.set_skip_local_files(true);
    let thread_id = thread_with_model(&f, "acp-model").await;
    let run = f.core.runs.admit(&thread_id, "hi", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);

    // `threads.usage` keeps the live context-occupancy reading for the composer gauge.
    let thread_usage = f
        .core
        .store
        .usage(&thread_id)
        .unwrap()
        .expect("thread context usage");
    assert_eq!(thread_usage.total_tokens, Some(1500));
    assert_eq!(thread_usage.context_window, Some(100_000));

    // `runs.usage` records the billable turn total (read back via thread_cumulative_tokens).
    let cumulative = f.core.store.thread_cumulative_tokens(&thread_id).unwrap();
    assert_eq!(cumulative.tokens_in, Some(9999));
    assert_eq!(cumulative.tokens_out, Some(111));
    assert_eq!(cumulative.tokens_total, Some(10_110));

    // `usage_requests` records the billable request row, not the context reading.
    let rows = f.core.store.effective_usage_requests(None).unwrap();
    assert_eq!(rows.len(), 1, "expected 1 billable request row: {rows:?}");
    assert_eq!(rows[0].input_tokens, Some(9999));
    assert_eq!(rows[0].output_tokens, Some(111));
    assert_eq!(rows[0].total_tokens, Some(10_110));
}

#[tokio::test]
async fn blank_request_id_keeps_distinct_acp_message_ids_and_deduplicates_replays() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("shared".into())).await;
            for id in ["A", "A", "B", "A"] {
                let update = usage(json!({
                    "sessionUpdate": "usage_update",
                    "request_id": " \t",
                    "messageId": id,
                    "inputTokens": 1200,
                    "outputTokens": 300
                }));
                let _ = events.send(update).await;
            }
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("acp-script", "acp", script).await;
    f.core.usage.set_skip_local_files(true);
    let thread = thread_with_model(&f, "acp-model").await;
    let run = f.core.runs.admit(&thread, "hi", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);

    let rows = f.core.store.effective_usage_requests(None).unwrap();
    let mut readings: Vec<_> = rows
        .iter()
        .map(|r| (r.request_id.as_deref(), r.total_tokens))
        .collect();
    readings.sort_unstable();
    assert_eq!(readings, [(Some("A"), Some(1500)), (Some("B"), Some(1500))]);
}

#[tokio::test]
async fn multi_message_deepseek_turn_keeps_per_message_ledger_rows_and_sums_run_usage() {
    let script: Script = Arc::new(move |_spec, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(EngineEvent::Usage(ThreadUsage {
                    total_tokens: Some(1200),
                    context_window: None,
                    raw: json!({
                        "inputTokens": 1000,
                        "outputTokens": 200,
                        "cacheReadTokens": 750,
                        "totalTokens": 1200
                    }),
                }))
                .await;
            let _ = events
                .send(EngineEvent::Usage(ThreadUsage {
                    total_tokens: Some(1800),
                    context_window: None,
                    raw: json!({
                        "inputTokens": 1500,
                        "outputTokens": 300,
                        "cacheReadTokens": 1000,
                        "totalTokens": 1800
                    }),
                }))
                .await;
            let _ = events
                .send(EngineEvent::Usage(ThreadUsage {
                    total_tokens: Some(3000),
                    context_window: None,
                    raw: json!({
                        "inputTokens": 2500,
                        "outputTokens": 500,
                        "cacheReadTokens": 1750,
                        "totalTokens": 3000,
                        "runSummaryOnly": true
                    }),
                }))
                .await;
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("deepseek-script", "deepseek", script).await;
    f.core.usage.set_skip_local_files(true);
    let thread_id = thread_with_model(&f, "deepseek-v4-flash").await;
    let run = f.core.runs.admit(&thread_id, "hi", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);

    // `usage_requests` keeps both per-message rows (not the runSummaryOnly frame).
    let rows = f.core.store.effective_usage_requests(None).unwrap();
    assert_eq!(rows.len(), 2, "expected 2 per-message rows: {rows:?}");
    let total_ledger: u64 = rows.iter().filter_map(|r| r.total_tokens).sum();
    assert_eq!(total_ledger, 3000);

    // `runs.usage` holds the sum of both messages in the turn.
    let cumulative = f.core.store.thread_cumulative_tokens(&thread_id).unwrap();
    assert_eq!(cumulative.tokens_in, Some(2500));
    assert_eq!(cumulative.tokens_out, Some(500));
    assert_eq!(cumulative.tokens_cached, Some(1750));
    assert_eq!(cumulative.tokens_total, Some(3000));
}

#[tokio::test]
async fn equal_counter_deepseek_rows_with_distinct_request_ids_both_record_and_replays_dedupe() {
    let script: Script = Arc::new(move |_spec, events, _| {
        tokio::spawn(async move {
            let row = |seq: u64| {
                EngineEvent::Usage(ThreadUsage {
                    total_tokens: Some(1850),
                    context_window: None,
                    raw: json!({
                        "inputTokens": 1000,
                        "outputTokens": 200,
                        "cacheReadTokens": 600,
                        "cacheWriteTokens": 50,
                        "totalTokens": 1850,
                        "inputAccounting": "disjoint",
                        "requestId": format!("dsh:sess-eq:{seq}")
                    }),
                })
            };
            // First call (seq 10) + immediate replay of seq 10 (must dedupe).
            let _ = events.send(row(10)).await;
            let _ = events.send(row(10)).await;
            // Second distinct call (seq 14) with identical counters (must record).
            let _ = events.send(row(14)).await;
            // Non-consecutive replay of seq 10 (must still dedupe via request_key).
            let _ = events.send(row(10)).await;
            // Turn summary for runs.usage (skipped by usage_requests).
            let _ = events
                .send(EngineEvent::Usage(ThreadUsage {
                    total_tokens: Some(3700),
                    context_window: None,
                    raw: json!({
                        "inputTokens": 2000,
                        "outputTokens": 400,
                        "cacheReadTokens": 1200,
                        "cacheWriteTokens": 100,
                        "totalTokens": 3700,
                        "inputAccounting": "disjoint",
                        "runSummaryOnly": true
                    }),
                }))
                .await;
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("deepseek-eq", "deepseek", script).await;
    f.core.usage.set_skip_local_files(true);
    let thread_id = thread_with_model(&f, "deepseek-v4-flash").await;
    let run = f.core.runs.admit(&thread_id, "hi", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);

    // Both distinct seqs (10 and 14) are recorded despite equal counters; replays of seq 10 are deduplicated.
    let rows = f.core.store.effective_usage_requests(None).unwrap();
    assert_eq!(rows.len(), 2, "expected 2 distinct request rows: {rows:?}");
    let mut ids: Vec<_> = rows
        .iter()
        .filter_map(|r| r.request_id.as_deref())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, vec!["dsh:sess-eq:10", "dsh:sess-eq:14"]);
    for row in &rows {
        assert_eq!(row.input_tokens, Some(1000));
        assert_eq!(row.cache_read_tokens, Some(600));
        assert_eq!(row.cache_write_tokens, Some(50));
        assert_eq!(row.output_tokens, Some(200));
        assert_eq!(row.total_tokens, Some(1850));
    }

    // `runs.usage` keeps tokens_in (3300 = 2000 + 1300) + tokens_out (400) == tokens_total (3700).
    let cumulative = f.core.store.thread_cumulative_tokens(&thread_id).unwrap();
    assert_eq!(cumulative.tokens_in, Some(3300));
    assert_eq!(cumulative.tokens_out, Some(400));
    assert_eq!(cumulative.tokens_cached, Some(1300));
    assert_eq!(cumulative.tokens_total, Some(3700));
}
