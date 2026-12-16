//! Live run usage: the turn pump records request-level rows for engine events, so a run has the
//! same identity, canonical counters and cost evidence as an imported request. The driver is the
//! scripted in-process one; payloads are fixtures and no provider is contacted.

use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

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
