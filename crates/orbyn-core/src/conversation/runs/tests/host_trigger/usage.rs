//! Slice 3 usage reconciliation: provider-reported compaction summarization becomes one
//! idempotent billable compaction row; covered-token estimates never become usage.

use super::*;

use crate::agents::usage::record_compaction_usage;

fn summarization_value() -> Value {
    json!({
        "trigger": "auto",
        "afterTokens": 100,
        "summarizationModel": "opencode-go/glm-5",
        "summarizationTokens": {"input": 5, "output": 5, "cacheRead": 1},
        "summarizationCostUsd": 0.0123,
    })
}

#[tokio::test]
async fn opencode_compaction_usage_is_one_idempotent_billable_row_marked_for_history_overlap() {
    let script: Script = Arc::new(move |_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-usage".into())).await;
            let _ = events.send(compacting(json!({"trigger": "auto"}))).await;
            let _ = events.send(compacted(summarization_value())).await;
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("opencode-usage", "opencode", script).await;
    let run = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);

    let rows = f.core.store.effective_usage_requests(None).unwrap();
    assert_eq!(
        rows.len(),
        1,
        "one billable row for the reported summarization call"
    );
    let row = &rows[0];
    assert_eq!(row.activity, "compaction");
    assert_eq!(row.operation, "billable");
    assert_eq!(row.harness, "opencode");
    assert_eq!(row.evidence, "provider_response");
    assert_eq!(row.model.as_deref(), Some("opencode-go/glm-5"));
    assert_eq!(row.input_tokens, Some(5));
    assert_eq!(row.output_tokens, Some(5));
    assert_eq!(row.cache_read_tokens, Some(1));
    assert_eq!(row.total_tokens, Some(11));
    assert_eq!(row.reported_cost, Some(0.0123));
    assert_eq!(row.reported_currency.as_deref(), Some("USD"));
    assert_eq!(row.overlap, "included_in_history");
    assert_eq!(row.run.as_deref(), Some(run.id.as_str()));
    assert!(
        row.request_key
            .starts_with("compaction:opencode-usage:s-usage:"),
        "{}",
        row.request_key
    );

    // Replaying the same event/sequence writes nothing new: the request key is stable.
    let seq = f
        .core
        .store
        .latest_custom_event_seq(&f.thread, "context.compacted")
        .unwrap()
        .unwrap();
    let thread = f.core.store.thread(&f.thread).unwrap();
    assert!(
        !record_compaction_usage(
            &f.core.store,
            &thread,
            &run.id,
            "opencode-usage",
            "opencode",
            seq,
            &summarization_value(),
        )
        .unwrap()
    );
    assert_eq!(
        f.core.store.effective_usage_requests(None).unwrap().len(),
        1
    );
}

#[tokio::test]
async fn covered_tokens_and_missing_reports_never_become_billable_usage() {
    let script: Script = Arc::new(move |_, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-covered".into())).await;
            // No summarization fields: coveredTokens is context metadata, never usage.
            let _ = events
                .send(compacted(json!({
                    "trigger": "auto",
                    "coveredTokens": 123_456,
                    "coveredItems": 4,
                })))
                .await;
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("opencode-covered", "opencode", script).await;
    let run = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    assert!(
        f.core
            .store
            .effective_usage_requests(None)
            .unwrap()
            .is_empty(),
        "coveredTokens is never written as billed usage"
    );
    // A direct call with only coveredTokens likewise writes nothing (and no estimate).
    let thread = f.core.store.thread(&f.thread).unwrap();
    let seq = f
        .core
        .store
        .latest_custom_event_seq(&f.thread, "context.compacted")
        .unwrap()
        .unwrap();
    assert!(
        !record_compaction_usage(
            &f.core.store,
            &thread,
            &run.id,
            "opencode-covered",
            "opencode",
            seq,
            &json!({"coveredTokens": 123_456}),
        )
        .unwrap()
    );
    assert!(
        f.core
            .store
            .effective_usage_requests(None)
            .unwrap()
            .is_empty()
    );
}
