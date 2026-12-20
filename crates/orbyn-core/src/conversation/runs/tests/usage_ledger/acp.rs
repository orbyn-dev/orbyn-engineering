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
