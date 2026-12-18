use orbyn_contracts::UsageReport;
use serde_json::json;

use super::super::{CURSOR, UsageCenter};
use crate::agents::usage::provider_usage::Provider;
use crate::agents::usage::requests::{RequestIdentity, ledger_request};

/// Cursor's account read has its own window: a read that covers the selected window and is fresh
/// is complete (a measured zero is a real zero); a narrower or stale read is partial and is never
/// a complete total. billed_cents stays the sum of known events; billed_read.complete carries the
/// completeness claim.
#[tokio::test]
async fn cursor_read_window_is_complete_only_when_it_covers_the_selected_window() {
    let dir = crate::testing::TempDir::new();
    let center = UsageCenter::new(dir.path()).unwrap();
    center.set_skip_local_files(true);
    let settings = crate::store::default_settings();
    let now_ms = u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp()).unwrap() * 1_000;
    let today_start = now_ms / 86_400_000 * 86_400_000;
    let selected_start = today_start - 6 * 86_400_000;
    let cursor = |report: &UsageReport| {
        report
            .engines
            .iter()
            .find(|row| row.engine == CURSOR)
            .cloned()
            .expect("a read reports the engine")
    };
    let store = crate::store::Store::open(&dir.path().join("partial.db"), "epoch-a").unwrap();

    // Read only the last two days of the seven-day selection on a fresh store: partial. The
    // zero is known only for the read window; the read window says so and a coverage note warns.
    store
        .record_account_report(CURSOR, today_start - 86_400_000, now_ms, &[], now_ms)
        .unwrap();
    let report = center
        .report(Some(&store), &settings, Some(7))
        .await
        .unwrap();
    let row = cursor(&report);
    assert_eq!(
        row.billed_cents,
        Some(0),
        "known events in the read window; not a complete total"
    );
    let read = row
        .billed_read
        .as_ref()
        .expect("the read window is reported");
    assert!(!read.complete, "the read starts after the selected window");
    assert!(
        row.coverage
            .iter()
            .any(|note| note.contains("Cursor account statement is partial")),
        "partial coverage is stated: {:?}",
        row.coverage
    );

    // A later read that reaches the selected start and now covers the whole selection: complete,
    // and a zero is a measured zero.
    store
        .record_account_report(CURSOR, selected_start, now_ms, &[], now_ms)
        .unwrap();
    let report = center
        .report(Some(&store), &settings, Some(7))
        .await
        .unwrap();
    let row = cursor(&report);
    assert_eq!(
        row.billed_cents,
        Some(0),
        "a complete read with no spend is measured zero"
    );
    let read = row
        .billed_read
        .as_ref()
        .expect("the read window is reported");
    assert!(
        read.complete,
        "the read covers the selected window and is fresh"
    );
    assert!(
        !row.coverage
            .iter()
            .any(|note| note.contains("Cursor account statement is partial"))
    );

    // A fresh-looking window that was read too long ago is stale: partial, not a complete total.
    let stale_store = crate::store::Store::open(&dir.path().join("stale.db"), "epoch-a").unwrap();
    let stale_at = now_ms.saturating_sub(120_000);
    stale_store
        .record_account_report(CURSOR, selected_start, stale_at, &[], stale_at)
        .unwrap();
    let report = center
        .report(Some(&stale_store), &settings, Some(7))
        .await
        .unwrap();
    let row = cursor(&report);
    let read = row
        .billed_read
        .as_ref()
        .expect("the read window is reported");
    assert!(
        !read.complete,
        "a read that ended before the selected window's end is stale"
    );
    assert!(
        row.coverage
            .iter()
            .any(|note| note.contains("Cursor account statement is partial")),
        "stale partial coverage is stated: {:?}",
        row.coverage
    );
}

fn route_identity(
    harness: &str,
    account: &str,
    request_id: &str,
    evidence: &str,
) -> RequestIdentity {
    RequestIdentity {
        request_key: None,
        workspace: None,
        account: account.to_owned(),
        harness: harness.to_owned(),
        backend: Some(format!("{harness}-backend")),
        endpoint: Some("https://api.example.test/v1".to_owned()),
        runtime_version: None,
        session: Some(format!("session-{harness}")),
        run: Some(format!("run-{harness}")),
        bot: None,
        attempt: 1,
        request_id: Some(request_id.to_owned()),
        sequence: 0,
        at: "2026-12-10T01:00:00Z".to_owned(),
        day: "2026-12-10".to_owned(),
        evidence: evidence.to_owned(),
        activity: "user".to_owned(),
        model: Some("gpt-5-mini".to_owned()),
        tier: None,
        semantics: None,
        operation: None,
        reported_cost: None,
        reported_currency: None,
        parent_key: None,
        overlap: None,
    }
}

/// Synthetic direct-API vs harness-session pair with the same model. The route identity
/// (harness/account/backend) keeps the two requests in separate engines and rows; nothing is
/// merged or counted twice. Live same-model route comparison remains blocked (#3536); this is a
/// local accounting invariant, not provider traffic.
#[tokio::test]
async fn direct_api_and_harness_routes_with_the_same_model_stay_separate() {
    let dir = crate::testing::TempDir::new();
    let center = UsageCenter::new(dir.path()).unwrap();
    center.set_skip_local_files(true);
    let settings = crate::store::default_settings();
    let store = crate::store::Store::open(&dir.path().join("orbyn.db"), "epoch-a").unwrap();
    let raw = |prompt: u64, completion: u64| {
        json!({
            "prompt_tokens": prompt,
            "completion_tokens": completion,
            "total_tokens": prompt + completion,
            "prompt_tokens_details": { "cached_tokens": 0 }
        })
    };
    let direct = ledger_request(
        &route_identity("openai", "openai-direct", "direct-1", "provider_response"),
        Provider::OpenAi,
        &raw(900, 100),
    )
    .expect("direct API block parses");
    let harness = ledger_request(
        &route_identity("pi", "pi-openai", "harness-1", "stream_final"),
        Provider::OpenAi,
        &raw(600, 200),
    )
    .expect("harness block parses");
    assert_ne!(
        direct.request_key, harness.request_key,
        "different route identity, different key"
    );
    assert!(store.record_usage_request(&direct).unwrap());
    assert!(store.record_usage_request(&harness).unwrap());

    let report = center.report(Some(&store), &settings, None).await.unwrap();
    let tokens = |engine: &str| -> u64 {
        report
            .engines
            .iter()
            .find(|row| row.engine == engine)
            .unwrap_or_else(|| panic!("no {engine} row"))
            .models
            .iter()
            .map(|model| model.input_tokens + model.output_tokens)
            .sum()
    };
    assert_eq!(
        tokens("openai"),
        1_000,
        "direct API route keeps its own total"
    );
    assert_eq!(tokens("pi"), 800, "harness route keeps its own total");
    assert_eq!(
        tokens("openai") + tokens("pi"),
        1_800,
        "no double count across routes"
    );
    for engine in ["openai", "pi"] {
        let row = report
            .engines
            .iter()
            .find(|row| row.engine == engine)
            .unwrap();
        assert_eq!(row.models.len(), 1, "{engine} keeps one model row");
        assert_eq!(
            row.models[0].model, "gpt-5-mini",
            "same model on both routes"
        );
    }
}
