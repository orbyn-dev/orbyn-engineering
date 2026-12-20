use super::*;

#[tokio::test]
async fn acp_run_totals_count_distinct_identified_increments_once() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("shared".into())).await;
            for id in ["A", "A", "B", "A"] {
                let update = usage(json!({
                    "sessionUpdate": "usage_update",
                    "requestId": id,
                    "inputTokens": 1200,
                    "outputTokens": 300,
                    "cacheReadTokens": 200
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
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.semantics == "increment"));
    assert!(rows.iter().all(|r| r.total_tokens == Some(1500)));

    // The thread holds the latest live reading, never the summed billable run.
    let latest = f.core.store.usage(&thread).unwrap().unwrap();
    assert_eq!(latest.raw["requestId"], "A");
    assert_eq!(latest.raw["inputTokens"], 1200);
    let counts = f.core.store.thread_cumulative_tokens(&thread).unwrap();
    assert_eq!(counts.tokens_total, Some(3000));
    assert_eq!(counts.tokens_in, Some(2400));
    assert_eq!(counts.tokens_out, Some(600));
    assert_eq!(counts.tokens_cached, Some(400));
    let batch = f
        .core
        .store
        .threads_cumulative_tokens(std::slice::from_ref(&thread))
        .unwrap();
    assert_eq!(batch[&thread], counts);
}

#[tokio::test]
async fn acp_context_between_and_after_increments_stays_separate_from_billing() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            for (id, used) in [("A", 700), ("B", 900)] {
                let update = usage(json!({
                    "sessionUpdate": "usage_update",
                    "messageId": id,
                    "inputTokens": 100,
                    "outputTokens": 30
                }));
                let _ = events.send(update).await;
                let context = ThreadUsage {
                    total_tokens: Some(used),
                    context_window: Some(10_000),
                    raw: json!({ "sessionUpdate": "usage_update", "used": used, "size": 10_000 }),
                };
                let _ = events.send(EngineEvent::Usage(context)).await;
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

    let context = f.core.store.usage(&thread).unwrap().unwrap();
    assert_eq!(context.total_tokens, Some(900));
    assert_eq!(context.context_window, Some(10_000));
    assert_eq!(
        f.core.store.effective_usage_requests(None).unwrap().len(),
        2
    );
    let counts = f.core.store.thread_cumulative_tokens(&thread).unwrap();
    assert_eq!(counts.tokens_total, Some(260));
    assert_eq!(counts.tokens_cached, None);
}

#[tokio::test]
async fn ambiguous_acp_streams_keep_the_latest_raw_reading() {
    let script: Script = Arc::new(|spec, events, _| {
        tokio::spawn(async move {
            let identified = json!({"requestId":"A","inputTokens":10,"outputTokens":2});
            let anonymous = json!({"inputTokens":20,"outputTokens":3});
            let partial = json!({"requestId":"B","inputTokens":40});
            let mut frames = vec![identified.clone(), anonymous, identified];
            if spec.prompt.ends_with("partial") {
                frames[1] = partial;
                frames.pop();
            } else if spec.prompt.ends_with("new") {
                frames[2]["requestId"] = json!("B");
                frames.push(json!({"requestId":"C","inputTokens":30,"outputTokens":1}));
            }
            for mut frame in frames {
                frame["sessionUpdate"] = json!("usage_update");
                let _ = events.send(usage(frame)).await;
            }
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("acp-script", "acp", script).await;
    for (prompt, input, output) in [
        ("replay", 10, Some(2)),
        ("new", 30, Some(1)),
        ("partial", 40, None),
    ] {
        let thread = thread_with_model(&f, "acp-model").await;
        let run = f.core.runs.admit(&thread, prompt, "t").unwrap();
        assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
        let counts = f.core.store.thread_cumulative_tokens(&thread).unwrap();
        assert_eq!(counts.tokens_in, Some(input));
        assert_eq!(counts.tokens_out, output);
    }
}

#[tokio::test]
async fn acp_prior_run_replay_alone_does_not_bill_the_same_request_twice() {
    check_acp_prior_run_replay(Replay::Only).await;
}

#[tokio::test]
async fn acp_prior_run_replay_before_context_and_new_increments_keeps_both_new_requests() {
    check_acp_prior_run_replay(Replay::NewRequests).await;
}

#[tokio::test]
async fn acp_prior_run_replay_with_only_context_preserves_the_gauge() {
    check_acp_prior_run_replay(Replay::Context).await;
}

#[tokio::test]
async fn acp_prior_run_replay_with_changed_counters_keeps_raw_fallback() {
    check_acp_prior_run_replay(Replay::Changed).await;
}

#[tokio::test]
async fn acp_prior_run_replay_after_context_does_not_bill_occupancy() {
    check_acp_prior_run_replay(Replay::ContextFirst).await;
}

#[tokio::test]
async fn acp_prior_run_replay_between_context_updates_keeps_only_the_latest_gauge() {
    check_acp_prior_run_replay(Replay::BetweenContexts).await;
}

#[derive(Clone, Copy)]
enum Replay {
    Only,
    Context,
    ContextFirst,
    BetweenContexts,
    NewRequests,
    Changed,
}

async fn check_acp_prior_run_replay(case: Replay) {
    let with_new_requests = matches!(case, Replay::NewRequests);
    let context_first = matches!(case, Replay::ContextFirst | Replay::BetweenContexts);
    let context_last = matches!(
        case,
        Replay::Context | Replay::NewRequests | Replay::BetweenContexts
    );
    let resumes: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
    let script: Script = {
        let resumes = resumes.clone();
        Arc::new(move |spec, events, _| {
            let resumed = spec.resume.is_some();
            resumes.lock().unwrap().push(spec.resume);
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("shared".into())).await;
                let increment = |id: &str, input: u64, output: u64| {
                    usage(json!({
                        "sessionUpdate": "usage_update",
                        "requestId": id,
                        "inputTokens": input,
                        "outputTokens": output
                    }))
                };
                let context = |used| {
                    EngineEvent::Usage(ThreadUsage {
                        total_tokens: Some(used),
                        context_window: Some(10_000),
                        raw: json!({ "sessionUpdate": "usage_update", "used": used, "size": 10_000 }),
                    })
                };
                if resumed && context_first {
                    let _ = events.send(context(800)).await;
                }
                let _ = events.send(increment("A", 100, 10)).await;
                if resumed && matches!(case, Replay::Changed) {
                    let _ = events.send(increment("A", 300, 30)).await;
                }
                if resumed && context_last {
                    if !context_first {
                        let _ = events.send(increment("A", 100, 10)).await;
                    }
                    let _ = events.send(context(900)).await;
                }
                if resumed && with_new_requests {
                    let _ = events.send(increment("B", 200, 20)).await;
                    let _ = events.send(increment("C", 400, 40)).await;
                }
                let _ = events.send(text("done")).await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture_family("acp-script", "acp", script).await;
    f.core.usage.set_skip_local_files(true);
    let thread = thread_with_model(&f, "acp-model").await;
    let store = &f.core.store;
    let mut runs = Vec::new();
    for prompt in ["first", "second"] {
        let run = f.core.runs.admit(&thread, prompt, "t").unwrap();
        assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
        wait_idle(&f.core).await;
        assert_eq!(
            store.run_usage_session(&run.id).unwrap().as_deref(),
            Some("shared")
        );
        runs.push(run.id);
    }
    assert_ne!(runs[0], runs[1]);
    assert_eq!(*resumes.lock().unwrap(), [None, Some("shared".to_owned())]);
    let rows = store.effective_usage_requests(None).unwrap();
    assert_eq!(rows.len(), if with_new_requests { 3 } else { 1 });
    for row in &rows {
        assert_eq!(row.session.as_deref(), Some("shared"));
        let owner = match row.request_id.as_deref() {
            Some("A") => &runs[0],
            Some("B" | "C") if with_new_requests => &runs[1],
            other => panic!("unexpected request {other:?}"),
        };
        assert_eq!(row.run.as_ref(), Some(owner));
    }
    let live = store.usage(&thread).unwrap().unwrap();
    if context_first || context_last {
        assert_eq!(
            live.total_tokens,
            Some(if context_last { 900 } else { 800 })
        );
        assert_eq!(live.context_window, Some(10_000));
    } else {
        assert_eq!(live.raw["requestId"], "A");
    }
    let counts = store.thread_cumulative_tokens(&thread).unwrap();
    let batch = store
        .threads_cumulative_tokens(std::slice::from_ref(&thread))
        .unwrap();
    assert_eq!(batch[&thread], counts);
    let input = match case {
        Replay::NewRequests => 700,
        Replay::Changed => 400,
        Replay::Only | Replay::Context | Replay::ContextFirst | Replay::BetweenContexts => 100,
    };
    assert_eq!(counts.tokens_total, Some(input + input / 10));
    assert_eq!(counts.tokens_in, Some(input));
    assert_eq!(counts.tokens_out, Some(input / 10));
    let fallback = store.run_usage_totals(None).unwrap();
    if matches!(case, Replay::Changed) {
        assert_eq!(fallback.len(), 1);
        assert_eq!((fallback[0].input, fallback[0].output), (300, 30));
    } else {
        assert!(fallback.is_empty());
    }
}
