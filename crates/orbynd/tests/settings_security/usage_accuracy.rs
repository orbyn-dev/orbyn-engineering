//! Numeric usage acceptance fixtures (U1-U7) through provider adapter -> store -> API.
//!
//! These cases use the real service, a real migrated store and real provider payload shapes.
//! They send no provider traffic: every provider frame is a local fixture (labelled synthetic).

use orbyn_core::agents::usage::provider_usage::{Provider, UsageStream, parse_usage};
use orbyn_core::agents::usage::requests::{
    RequestIdentity, ledger_request, ledger_request_from_parsed, request_key, utc_day,
};
use orbyn_core::store::{Store, parse_billed_events};
use serde_json::{Value, json};
use support::{Options, TempDir};

use crate::support;

const AT: &str = "2026-12-10T01:00:00Z";

fn isolated_env(dir: &TempDir) -> Options {
    let claude = dir.path().join("claude-home");
    let codex = dir.path().join("codex-home");
    let pi = dir.path().join("pi-home");
    let xdg = dir.path().join("xdg-data");
    let home = dir.path().join("home");
    Options {
        env: vec![
            (
                "CLAUDE_CONFIG_DIR".into(),
                claude.to_string_lossy().into_owned(),
            ),
            ("CODEX_HOME".into(), codex.to_string_lossy().into_owned()),
            (
                "PI_CODING_AGENT_DIR".into(),
                pi.to_string_lossy().into_owned(),
            ),
            ("XDG_DATA_HOME".into(), xdg.to_string_lossy().into_owned()),
            ("HOME".into(), home.to_string_lossy().into_owned()),
        ],
        ..Options::default()
    }
}

async fn start_fixture() -> (TempDir, support::Service, Store) {
    let dir = TempDir::new();
    let service = support::Service::start(&dir.path().join("data"), isolated_env(&dir));
    let store = Store::open(&dir.path().join("data/orbyn.sqlite3"), "fixture").unwrap();
    (dir, service, store)
}

fn identity(harness: &str, account: &str, request_id: &str, at: &str) -> RequestIdentity {
    RequestIdentity {
        harness: harness.into(),
        account: account.into(),
        request_id: (!request_id.is_empty()).then(|| request_id.to_owned()),
        at: at.into(),
        day: utc_day(at).unwrap_or_default(),
        evidence: "provider_response".into(),
        ..RequestIdentity::default()
    }
}

fn record(store: &Store, identity: &RequestIdentity, provider: Provider, raw: &Value) -> bool {
    let row = ledger_request(identity, provider, raw).expect("usage block parses");
    store.record_usage_request(&row).unwrap()
}

fn engine_of(report: &Value, name: &str) -> Value {
    report["engines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["engine"] == name)
        .unwrap_or_else(|| panic!("no {name} row in {report}"))
        .clone()
}

fn model_of(report: &Value, engine: &str, model: &str) -> Value {
    engine_of(report, engine)["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["model"] == model)
        .unwrap_or_else(|| panic!("no {model} model in {report}"))
        .clone()
}

fn engine_tokens(engine: &Value) -> u64 {
    engine["days"]
        .as_array()
        .unwrap()
        .iter()
        .map(|day| day["tokens"].as_u64().unwrap_or(0))
        .sum()
}

fn assert_close(actual: &Value, expected: f64, label: &str) {
    let actual = actual
        .as_f64()
        .unwrap_or_else(|| panic!("{label}: not a number: {actual}"));
    assert!(
        (actual - expected).abs() < 1e-9,
        "{label}: expected {expected}, got {actual}"
    );
}

fn cache_hit(model: &Value) -> f64 {
    let input = model["input_tokens"].as_u64().unwrap();
    let read = model["cache_read_tokens"].as_u64().unwrap();
    let write = model["cache_write_tokens"].as_u64().unwrap();
    read as f64 / (input + read + write) as f64
}

async fn put_prices(service: &support::Service, prices: Value) {
    let mut settings = service.json("/api/settings").await;
    settings["model_prices"] = prices;
    let response = service
        .client
        .put(format!("{}/api/settings", service.url))
        .bearer_auth(&service.token)
        .json(&settings)
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success(), "{}", response.status());
}

fn row_of<'a>(page: &'a Value, request_id: &str) -> &'a Value {
    page["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["request_id"] == request_id)
        .unwrap_or_else(|| panic!("no request {request_id} in {page}"))
}

/// U1: OpenAI-compatible prompt 1,000 incl. 600 cached, output 200 incl. 50 reasoning ->
/// total 1,200, uncached input 400, cache hit 60%; a repeated final frame adds nothing.
#[tokio::test]
async fn u1_openai_compatible_cached_prompt_and_reasoning_count_once() {
    let (_dir, service, store) = start_fixture().await;
    let final_frame = json!({
        "choices": [],
        "usage": {
            "prompt_tokens": 1000,
            "completion_tokens": 200,
            "total_tokens": 1200,
            "prompt_tokens_details": { "cached_tokens": 600 },
            "completion_tokens_details": { "reasoning_tokens": 50 },
            "x_vendor_extra": { "ignored": true }
        }
    });
    let mut stream = UsageStream::new(Provider::OpenAi);
    assert!(!stream.observe(&json!({ "choices": [{ "delta": { "content": "hi" } }] })));
    assert!(stream.observe(&final_frame));
    // A repeated terminal frame is the same reading, not another request.
    assert!(stream.observe(&final_frame));
    let parsed = stream.finish().expect("stream reports usage");
    assert_eq!(parsed.tokens.total(), Some(1200));
    assert_eq!(parsed.tokens.input, Some(400));
    assert_eq!(parsed.tokens.output, Some(200));
    assert_eq!(parsed.tokens.cache_read, Some(600));
    assert_eq!(
        parsed.tokens.cache_write, None,
        "OpenAI-compatible reports no cache write: unknown, not zero"
    );
    assert_eq!(parsed.tokens.reasoning, Some(50));
    assert!((parsed.tokens.cache_hit().unwrap() - 0.6).abs() < 1e-9);

    let mut id = identity("pi", "pi-openai", "chatcmpl-u1", AT);
    id.model = Some("gpt-5-mini".into());
    id.evidence = "stream_final".into();
    let row = ledger_request_from_parsed(&id, Provider::OpenAi, &parsed);
    assert!(store.record_usage_request(&row).unwrap());
    // The same final frame imported again does not add a second request.
    assert!(!store.record_usage_request(&row).unwrap());
    let stored = store.usage_request(&row.request_key).unwrap().unwrap();
    assert!(
        stored
            .raw_usage
            .as_deref()
            .unwrap()
            .contains("x_vendor_extra"),
        "unknown provider fields are preserved in the stored usage block"
    );

    let report = service.json("/api/usage").await;
    let model = model_of(&report, "pi", "gpt-5-mini");
    assert_eq!(model["input_tokens"], 400);
    assert_eq!(model["output_tokens"], 200);
    assert_eq!(model["cache_read_tokens"], 600);
    assert_eq!(model["cache_write_tokens"], 0);
    assert_eq!(
        model["reasoning_tokens"], 50,
        "reasoning is a subset of output"
    );
    assert_eq!(model["unknown_tokens"].as_u64().unwrap_or(0), 0);
    assert!((cache_hit(&model) - 0.6).abs() < 1e-9);
    assert_eq!(engine_tokens(&engine_of(&report, "pi")), 1200);

    let page = service.json("/api/usage/requests").await;
    assert_eq!(page["requests"].as_array().unwrap().len(), 1);
    let row = row_of(&page, "chatcmpl-u1");
    assert_eq!(row["total_tokens"], 1200);
    assert_eq!(row["input_tokens"], 400);
    assert_eq!(row["cache_read_tokens"], 600);
    assert!(
        row["cache_write_tokens"].is_null(),
        "unreported cache write stays null, not 0"
    );
    assert_eq!(row["reasoning_tokens"], 50);
    assert_eq!(row["attempt"], 0);
    assert_eq!(row["billable"], true);
    assert_eq!(row["evidence"], "stream_final");
}

/// U2: Anthropic uncached 300, read 600, write 100, output 200 -> total 1,200, effective
/// input 1,000, cache hit 60%; the cache-creation breakdown does not add a second write.
#[tokio::test]
async fn u2_anthropic_cache_write_breakdown_is_not_charged_twice() {
    let (_dir, service, store) = start_fixture().await;
    let start = json!({
        "type": "message_start",
        "message": { "usage": {
            "input_tokens": 300,
            "output_tokens": 1,
            "cache_read_input_tokens": 600,
            "cache_creation_input_tokens": 100,
            "cache_creation": {
                "ephemeral_5m_input_tokens": 60,
                "ephemeral_1h_input_tokens": 40
            }
        } }
    });
    let delta = json!({
        "type": "message_delta",
        "usage": { "output_tokens": 200 }
    });
    let mut stream = UsageStream::new(Provider::Anthropic);
    stream.observe(&start);
    stream.observe(&delta);
    stream.observe(&delta);
    let parsed = stream.finish().expect("anthropic stream usage");
    assert_eq!(parsed.tokens.total(), Some(1200));
    assert_eq!(parsed.tokens.input, Some(300));
    assert_eq!(parsed.tokens.output, Some(200));
    assert_eq!(parsed.tokens.cache_read, Some(600));
    assert_eq!(
        parsed.tokens.cache_write,
        Some(100),
        "5m + 1h is a breakdown of 100, not 200"
    );
    assert_eq!(parsed.tokens.effective_input(), Some(1000));
    assert!((parsed.tokens.cache_hit().unwrap() - 0.6).abs() < 1e-9);

    let mut id = identity("claude", "claude-work", "msg-u2", AT);
    id.model = Some("claude-sonnet-4-5".into());
    id.evidence = "stream_final".into();
    let row = ledger_request_from_parsed(&id, Provider::Anthropic, &parsed);
    assert!(store.record_usage_request(&row).unwrap());
    let stored = store.usage_request(&row.request_key).unwrap().unwrap();
    assert!(
        stored
            .raw_usage
            .as_deref()
            .unwrap()
            .contains("ephemeral_5m_input_tokens"),
        "the write-duration breakdown is kept as evidence, not charged again"
    );

    let report = service.json("/api/usage").await;
    let model = model_of(&report, "claude", "claude-sonnet-4-5");
    assert_eq!(model["input_tokens"], 300);
    assert_eq!(model["output_tokens"], 200);
    assert_eq!(model["cache_read_tokens"], 600);
    assert_eq!(model["cache_write_tokens"], 100);
    assert!((cache_hit(&model) - 0.6).abs() < 1e-9);
    assert_eq!(engine_tokens(&engine_of(&report, "claude")), 1200);

    let page = service.json("/api/usage/requests").await;
    let row = row_of(&page, "msg-u2");
    assert_eq!(row["total_tokens"], 1200);
    assert_eq!(row["cache_write_tokens"], 100);
    assert_eq!(row["prompt_tokens"], 1000);
}

/// U3: DeepSeek prompt 1,000 = 750 hits + 250 misses, completion 200 -> total 1,200 and cache
/// hit 75%; an absent hit counter leaves the split unknown rather than reporting 0%.
#[tokio::test]
async fn u3_deepseek_hit_and_miss_split_and_absent_hit_counter_unknown() {
    let (_dir, service, store) = start_fixture().await;
    let raw = json!({
        "prompt_tokens": 1000,
        "completion_tokens": 200,
        "total_tokens": 1200,
        "prompt_cache_hit_tokens": 750,
        "prompt_cache_miss_tokens": 250,
        "completion_tokens_details": { "reasoning_tokens": 30 }
    });
    let parsed = parse_usage(Provider::DeepSeek, &raw).expect("deepseek usage");
    assert_eq!(parsed.tokens.total(), Some(1200));
    assert_eq!(parsed.tokens.cache_read, Some(750));
    assert_eq!(parsed.tokens.input, Some(250));
    assert_eq!(parsed.tokens.output, Some(200));
    assert!((parsed.tokens.cache_hit().unwrap() - 0.75).abs() < 1e-9);

    let mut id = identity("deepseek", "deepseek-api", "ds-hit", AT);
    id.model = Some("deepseek-chat".into());
    assert!(record(&store, &id, Provider::DeepSeek, &raw));

    // Absent hit counter: total stays known, the cache split is unknown (not 0%).
    let unknown = json!({
        "prompt_tokens": 1000,
        "completion_tokens": 200,
        "total_tokens": 1200
    });
    let parsed_unknown = parse_usage(Provider::DeepSeek, &unknown).expect("deepseek usage");
    assert_eq!(parsed_unknown.tokens.total(), Some(1200));
    assert_eq!(parsed_unknown.tokens.cache_read, None);
    assert_eq!(parsed_unknown.tokens.input, None);
    assert_eq!(parsed_unknown.tokens.cache_hit(), None);
    let mut id2 = identity("deepseek", "deepseek-api", "ds-unknown", AT);
    id2.model = Some("deepseek-chat".into());
    assert!(record(&store, &id2, Provider::DeepSeek, &unknown));

    let report = service.json("/api/usage").await;
    let model = model_of(&report, "deepseek", "deepseek-chat");
    assert_eq!(model["input_tokens"], 250);
    assert_eq!(model["cache_read_tokens"], 750);
    assert_eq!(model["output_tokens"], 400, "200 + 200");
    assert_eq!(
        model["unknown_tokens"], 1000,
        "the second prompt's split is unknown"
    );
    assert_eq!(engine_tokens(&engine_of(&report, "deepseek")), 2400);

    let page = service.json("/api/usage/requests").await;
    let known = row_of(&page, "ds-hit");
    assert_eq!(known["cache_read_tokens"], 750);
    assert_eq!(known["input_tokens"], 250);
    assert_eq!(known["total_tokens"], 1200);
    let missing = row_of(&page, "ds-unknown");
    assert!(
        missing["cache_read_tokens"].is_null(),
        "absent is not zero: {missing}"
    );
    assert!(
        missing["input_tokens"].is_null(),
        "absent is not zero: {missing}"
    );
    assert_eq!(missing["prompt_tokens"], 1000);
    assert_eq!(missing["total_tokens"], 1200);
    assert_eq!(missing["pricing_source"], "unpriced");
}

/// U4: cumulative snapshots 100, 140, 140 after reconnect -> 140; a new attempt billed 20 ->
/// 160 combined; a context reading of 70 alone adds zero billable evidence.
#[tokio::test]
async fn u4_cumulative_snapshots_new_attempt_and_context_reading() {
    let (_dir, service, store) = start_fixture().await;
    for (sequence, total) in [100u64, 140, 140].into_iter().enumerate() {
        let raw = json!({
            "total": { "totalTokens": total },
            "modelContextWindow": 200000
        });
        let mut id = identity(
            "codex",
            "codex",
            "",
            &format!("2026-12-10T01:00:0{sequence}Z"),
        );
        id.session = Some("sess-1".into());
        id.sequence = sequence as u32;
        id.model = Some("gpt-5-codex".into());
        id.evidence = "stream_final".into();
        let parsed = parse_usage(Provider::Codex, &raw).expect("codex snapshot");
        assert_eq!(parsed.tokens.total(), Some(total));
        assert_eq!(parsed.semantics, "cumulative");
        let row = ledger_request_from_parsed(&id, Provider::Codex, &parsed);
        store.record_usage_request(&row).unwrap();
    }
    let after_snapshots = service.json("/api/usage").await;
    assert_eq!(engine_tokens(&engine_of(&after_snapshots, "codex")), 140);

    // A new attempt is its own billable request, counted on top of the first attempt.
    let attempt = json!({ "last": { "inputTokens": 20, "outputTokens": 0 } });
    let mut attempt_id = identity("codex", "codex", "attempt-2", AT);
    attempt_id.session = Some("sess-1".into());
    attempt_id.attempt = 1;
    attempt_id.model = Some("gpt-5-codex".into());
    attempt_id.sequence = 3;
    let parsed_attempt = parse_usage(Provider::Codex, &attempt).expect("codex increment");
    assert_eq!(parsed_attempt.semantics, "increment");
    let row = ledger_request_from_parsed(&attempt_id, Provider::Codex, &parsed_attempt);
    store.record_usage_request(&row).unwrap();

    // A context reading of 70 is occupancy only: recorded for reference, never billable.
    let context_raw = json!({ "used": 70, "size": 200000 });
    let parsed_context = parse_usage(Provider::Acp, &context_raw).expect("context reading");
    assert_eq!(parsed_context.operation, "context");
    assert_eq!(parsed_context.tokens.total(), None);
    let mut context_id = identity("codex", "codex", "ctx-u4", AT);
    context_id.model = Some("gpt-5-codex".into());
    let context_row = ledger_request_from_parsed(&context_id, Provider::Acp, &parsed_context);
    assert!(store.record_usage_request(&context_row).unwrap());

    let report = service.json("/api/usage").await;
    let engine = engine_of(&report, "codex");
    assert_eq!(
        engine_tokens(&engine),
        160,
        "140 snapshot + 20 attempt; context adds 0"
    );

    let page = service.json("/api/usage/requests").await;
    assert_eq!(page["total"], 3);
    let requests = page["requests"].as_array().unwrap();
    let snapshot = requests
        .iter()
        .find(|row| row["request_id"].is_null() && row["operation"] == "billable")
        .expect("one effective cumulative snapshot");
    assert_eq!(snapshot["total_tokens"], 140);
    assert_eq!(snapshot["semantics"], "cumulative");
    let attempt_row = row_of(&page, "attempt-2");
    assert_eq!(attempt_row["total_tokens"], 20);
    assert_eq!(attempt_row["attempt"], 1);
    let context_row = row_of(&page, "ctx-u4");
    assert_eq!(context_row["operation"], "context");
    assert_eq!(context_row["billable"], false);
    assert!(context_row["total_tokens"].is_null());
    assert!(
        page["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note.as_str().unwrap().contains("context-occupancy")),
        "coverage labels the context reading: {page}"
    );

    // Pagination: newest first, `before` walks older pages, total counts all rows.
    let first = service.json("/api/usage/requests?limit=1").await;
    assert_eq!(first["requests"].as_array().unwrap().len(), 1);
    assert_eq!(first["total"], 3);
    let cursor = first["next_before"].as_i64().expect("a next page cursor");
    let second = service
        .json(&format!("/api/usage/requests?limit=1&before={cursor}"))
        .await;
    assert_eq!(second["requests"].as_array().unwrap().len(), 1);
    assert_ne!(
        first["requests"][0]["id"], second["requests"][0]["id"],
        "the second page does not repeat the first page's row"
    );
    let bad = service
        .get("/api/usage/requests?before=abc")
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 400);
    assert_eq!(bad.json::<Value>().await.unwrap()["code"], "invalid_input");
}

/// U5: two accounts on one driver, distinct calls 600 and 400, the first repeated in imported
/// history -> 1,000 combined, separate account rows, and a model switch mid-thread keeps
/// both model identities.
#[tokio::test]
async fn u5_two_accounts_dedupe_imported_history_and_keep_models() {
    let (_dir, service, store) = start_fixture().await;
    let first = json!({
        "input_tokens": 600,
        "output_tokens": 0,
        "model": "claude-sonnet-4-5"
    });
    let second = json!({
        "input_tokens": 400,
        "output_tokens": 0,
        "model": "claude-opus-4-1"
    });
    let mut work = identity("claude", "claude-work", "m-1", AT);
    work.session = Some("sess-1".into());
    work.model = Some("claude-sonnet-4-5".into());
    let mut personal = identity("claude", "claude-personal", "m-2", AT);
    personal.session = Some("sess-1".into());
    personal.model = Some("claude-opus-4-1".into());
    assert!(record(&store, &work, Provider::Anthropic, &first));
    assert!(record(&store, &personal, Provider::Anthropic, &second));

    // The first call seen again in imported history carries the same request identity.
    let mut imported = ledger_request(&work, Provider::Anthropic, &first).unwrap();
    imported.evidence = "history_scan".into();
    assert!(
        !store.record_usage_request(&imported).unwrap(),
        "the same request in imported history is counted once"
    );

    let report = service.json("/api/usage").await;
    let engine = engine_of(&report, "claude");
    assert_eq!(
        engine_tokens(&engine),
        1000,
        "600 + 400, not 600 + 600 + 400"
    );
    let accounts = engine["accounts"].as_array().unwrap();
    assert_eq!(accounts.len(), 2, "separate account rows: {engine}");
    let work_row = accounts
        .iter()
        .find(|row| row["account"] == "claude-work")
        .unwrap();
    assert_eq!(work_row["tokens"], 600);
    assert_eq!(work_row["models"], json!(["claude-sonnet-4-5"]));
    let personal_row = accounts
        .iter()
        .find(|row| row["account"] == "claude-personal")
        .unwrap();
    assert_eq!(personal_row["tokens"], 400);
    assert_eq!(personal_row["models"], json!(["claude-opus-4-1"]));
    assert_eq!(
        model_of(&report, "claude", "claude-sonnet-4-5")["input_tokens"],
        600
    );
    assert_eq!(
        model_of(&report, "claude", "claude-opus-4-1")["input_tokens"],
        400
    );

    let page = service.json("/api/usage/requests").await;
    assert_eq!(page["requests"].as_array().unwrap().len(), 2);
    assert_eq!(row_of(&page, "m-1")["account"], "claude-work");
    assert_eq!(row_of(&page, "m-1")["model"], "claude-sonnet-4-5");
    assert_eq!(row_of(&page, "m-2")["account"], "claude-personal");
    assert_eq!(row_of(&page, "m-2")["model"], "claude-opus-4-1");
}

/// U6: a parent total of 1,000 that explicitly includes a worker's 300 gives a Crew total of
/// 1,000 with the 300 contribution shown once; an unspecified overlap stays unreconciled.
#[tokio::test]
async fn u6_parent_worker_inclusion_counts_once_and_unreconciled_stays_visible() {
    let (_dir, service, store) = start_fixture().await;
    let mut parent_id = identity("claude", "claude-work", "parent-u6", AT);
    parent_id.model = Some("claude-sonnet-4-5".into());
    parent_id.overlap = Some("includes_children".into());
    let parent_key = request_key(&parent_id);
    assert!(record(
        &store,
        &parent_id,
        Provider::Anthropic,
        &json!({
            "input_tokens": 1000,
            "output_tokens": 0,
            "model": "claude-sonnet-4-5"
        })
    ));

    let mut worker_id = identity(
        "claude",
        "claude-work",
        "worker-u6",
        &"2026-12-10T01:00:01Z",
    );
    worker_id.model = Some("claude-sonnet-4-5".into());
    worker_id.parent_key = Some(parent_key.clone());
    worker_id.overlap = Some("included_in_parent".into());
    assert!(record(
        &store,
        &worker_id,
        Provider::Anthropic,
        &json!({
            "input_tokens": 300,
            "output_tokens": 0,
            "model": "claude-sonnet-4-5"
        })
    ));

    let report = service.json("/api/usage").await;
    let engine = engine_of(&report, "claude");
    assert_eq!(
        engine_tokens(&engine),
        1000,
        "parent total already includes the worker"
    );
    let contributions = engine["contributions"].as_array().unwrap();
    assert_eq!(
        contributions.len(),
        1,
        "the worker contribution is shown once: {engine}"
    );
    assert_eq!(contributions[0]["tokens"], 300);
    assert_eq!(contributions[0]["relation"], "included_in_parent");
    assert_eq!(contributions[0]["parent_key"], parent_key);
    assert!(
        engine["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note.as_str().unwrap().contains("included in its parent")),
        "coverage labels the included contribution: {engine}"
    );

    // Without explicit evidence, overlap stays unreconciled: both sides stay visible/counted.
    let mut unreconciled_id = identity(
        "claude",
        "claude-work",
        "worker-u6b",
        &"2026-12-10T01:00:02Z",
    );
    unreconciled_id.model = Some("claude-sonnet-4-5".into());
    unreconciled_id.parent_key = Some(parent_key.clone());
    unreconciled_id.overlap = Some("unreconciled".into());
    assert!(record(
        &store,
        &unreconciled_id,
        Provider::Anthropic,
        &json!({
            "input_tokens": 50,
            "output_tokens": 0,
            "model": "claude-sonnet-4-5"
        })
    ));
    let report = service.json("/api/usage").await;
    let engine = engine_of(&report, "claude");
    assert_eq!(
        engine_tokens(&engine),
        1050,
        "unreconciled overlap is not silently merged"
    );
    assert!(
        engine["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note.as_str().unwrap().contains("unreconciled")),
        "coverage flags the unreconciled overlap: {engine}"
    );

    let page = service.json("/api/usage/requests").await;
    let parent = row_of(&page, "parent-u6");
    assert_eq!(parent["billable"], true);
    assert_eq!(parent["overlap"], "includes_children");
    let worker = row_of(&page, "worker-u6");
    assert_eq!(worker["billable"], false, "counted once under the parent");
    assert_eq!(worker["overlap"], "included_in_parent");
    assert_eq!(worker["total_tokens"], 300);
    let unreconciled = row_of(&page, "worker-u6b");
    assert_eq!(unreconciled["billable"], true);
    assert_eq!(unreconciled["overlap"], "unreconciled");
    assert!(
        page["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note.as_str().unwrap().contains("unreconciled")),
        "request coverage flags the unreconciled overlap: {page}"
    );
}

/// U7: rates 2/M uncached, 1/M cache read, 4/M output and the first fixture -> estimate
/// 0.0022; a reported 0.0020 replaces that estimate for the request; a separate account
/// billing total is never added to the local estimate.
#[tokio::test]
async fn u7_rate_card_estimate_reported_cost_replacement_and_separate_account_billing() {
    let (_dir, service, store) = start_fixture().await;
    put_prices(
        &service,
        json!([{
            "model": "gpt-5-mini",
            "input": 2.0,
            "output": 4.0,
            "cache_read": 1.0,
            "cache_write": 0.0
        }]),
    )
    .await;

    let first = json!({
        "prompt_tokens": 1000,
        "completion_tokens": 200,
        "prompt_tokens_details": { "cached_tokens": 600 },
        "completion_tokens_details": { "reasoning_tokens": 50 }
    });
    let mut id = identity("pi", "pi-openai", "u7-1", AT);
    id.model = Some("gpt-5-mini".into());
    let original_key = request_key(&id);
    assert!(record(&store, &id, Provider::OpenAi, &first));

    let report = service.json("/api/usage").await;
    let model = model_of(&report, "pi", "gpt-5-mini");
    assert_close(&model["estimated_cost"], 0.0022, "rate-card estimate");
    assert!(
        model["reported_cost"].is_null(),
        "no provider-reported charge yet"
    );
    assert_eq!(model["pricing_source"], "rate_card");
    assert_eq!(model["cost_currency"], "USD");
    assert_eq!(model["rate_version"], "undated");
    let page = service.json("/api/usage/requests").await;
    let row = row_of(&page, "u7-1");
    assert_close(&row["estimated_cost"], 0.0022, "request estimate");
    assert_eq!(row["pricing_source"], "rate_card");

    // The provider later reports 0.0020 for that exact request: a replacement correction.
    let corrected_raw = json!({
        "prompt_tokens": 1000,
        "completion_tokens": 200,
        "prompt_tokens_details": { "cached_tokens": 600 },
        "completion_tokens_details": { "reasoning_tokens": 50 },
        "cost": { "total": 0.002, "currency": "USD" }
    });
    let mut fix_id = identity("pi", "pi-openai", "u7-fix", AT);
    fix_id.model = Some("gpt-5-mini".into());
    let mut fix = ledger_request(&fix_id, Provider::OpenAi, &corrected_raw).unwrap();
    fix.request_key = "u7-reported-fix".into();
    fix.semantics = "replacement".into();
    fix.replaces_key = Some(original_key.clone());
    assert_eq!(fix.reported_cost, Some(0.002));
    assert!(store.record_usage_request(&fix).unwrap());

    let report = service.json("/api/usage").await;
    let model = model_of(&report, "pi", "gpt-5-mini");
    assert!(
        model["estimated_cost"].is_null(),
        "reported cost replaces the estimate: {model}"
    );
    assert_close(&model["reported_cost"], 0.0020, "reported charge");
    assert_eq!(model["pricing_source"], "reported");
    assert_eq!(model["reported_currency"], "USD");
    assert_eq!(
        model["input_tokens"], 400,
        "the replacement does not double the tokens"
    );
    assert_eq!(engine_tokens(&engine_of(&report, "pi")), 1200);

    let page = service.json("/api/usage/requests").await;
    assert_eq!(
        page["requests"].as_array().unwrap().len(),
        1,
        "the replaced original is superseded, not shown as a second request: {page}"
    );
    let row = row_of(&page, "u7-fix");
    assert!(row["estimated_cost"].is_null());
    assert_close(&row["reported_cost"], 0.0020, "reported request cost");
    assert_eq!(row["pricing_source"], "reported");

    // A separate account billing reading (Cursor's billed events) is never added to cost.
    let events = parse_billed_events(
        "cursor",
        &json!({ "usageEventsDisplay": [{
            "timestamp": "1791691200000",
            "model": "claude-4.5",
            "conversationId": "conversation-u7",
            "tokenUsage": {
                "inputTokens": 100,
                "cacheReadTokens": 0,
                "cacheWriteTokens": 0,
                "outputTokens": 40,
                "totalCents": 500
            }
        }] }),
    );
    store.record_billed_events(&events).unwrap();
    let report = service.json("/api/usage").await;
    let cursor = engine_of(&report, "cursor");
    assert_eq!(
        cursor["billed_cents"], 500,
        "account billing stays its own reading"
    );
    assert!(
        cursor["estimated_cost"].is_null(),
        "billed cents are not an estimate"
    );
    assert!(
        cursor["reported_cost"].is_null(),
        "billed cents are not a request-reported cost"
    );
    let pi = engine_of(&report, "pi");
    assert_close(
        &pi["reported_cost"],
        0.0020,
        "the local estimate/report is unchanged",
    );
}

/// A changed price sheet: each request day uses the latest rate effective on or before it,
/// and the row names the rate version that priced it.
#[tokio::test]
async fn changed_price_sheet_keeps_older_days_on_their_own_rate() {
    let (_dir, service, store) = start_fixture().await;
    put_prices(
        &service,
        json!([
            {
                "model": "m-date",
                "input": 10.0,
                "output": 0.0,
                "cache_read": 0.0,
                "cache_write": 0.0,
                "effective_from": "2026-12-01"
            },
            {
                "model": "m-date",
                "input": 20.0,
                "output": 0.0,
                "cache_read": 0.0,
                "cache_write": 0.0,
                "effective_from": "2026-12-10"
            }
        ]),
    )
    .await;
    let raw = json!({
        "prompt_tokens": 1000,
        "completion_tokens": 0,
        "prompt_tokens_details": { "cached_tokens": 0 }
    });
    for (request_id, at) in [
        ("old-day", "2026-12-05T10:00:00Z"),
        ("new-day", "2026-12-10T10:00:00Z"),
    ] {
        let mut id = identity("pi", "pi-date", request_id, at);
        id.model = Some("m-date".into());
        assert!(record(&store, &id, Provider::OpenAi, &raw));
    }
    let report = service.json("/api/usage").await;
    let model = model_of(&report, "pi", "m-date");
    assert_close(
        &model["estimated_cost"],
        0.03,
        "0.01 on the old rate + 0.02 on the new rate",
    );
    assert_eq!(model["pricing_source"], "rate_card");
    assert!(
        model["rate_version"].is_null(),
        "mixed rate versions are not one version"
    );
    let page = service.json("/api/usage/requests").await;
    assert_close(
        &row_of(&page, "old-day")["estimated_cost"],
        0.01,
        "old rate",
    );
    assert_eq!(row_of(&page, "old-day")["rate_version"], "2026-12-01");
    assert_close(
        &row_of(&page, "new-day")["estimated_cost"],
        0.02,
        "new rate",
    );
    assert_eq!(row_of(&page, "new-day")["rate_version"], "2026-12-10");
}

/// Long-context rates apply to a request above the configured effective-input threshold;
/// a request below it uses the standard rates.
#[tokio::test]
async fn long_context_rates_apply_per_request_above_the_threshold() {
    let (_dir, service, store) = start_fixture().await;
    put_prices(
        &service,
        json!([{
            "model": "long-model",
            "input": 2.0,
            "output": 4.0,
            "cache_read": 1.0,
            "cache_write": 0.0,
            "long_context_threshold": 1000,
            "long_context_input": 4.0,
            "long_context_output": 8.0,
            "long_context_cache_read": 2.0,
            "long_context_cache_write": 0.0
        }]),
    )
    .await;
    let record_one = |store: &Store, request_id: &str, prompt: u64| {
        let mut id = identity("pi", "pi-long", request_id, AT);
        id.model = Some("long-model".into());
        assert!(record(
            store,
            &id,
            Provider::OpenAi,
            &json!({
                "prompt_tokens": prompt,
                "completion_tokens": 200,
                "prompt_tokens_details": { "cached_tokens": 0 }
            })
        ));
    };
    record_one(&store, "over", 1001);
    record_one(&store, "under", 900);
    let page = service.json("/api/usage/requests").await;
    assert_close(
        &row_of(&page, "over")["estimated_cost"],
        1001.0 * 4.0 / 1e6 + 200.0 * 8.0 / 1e6,
        "long-context rates above the threshold",
    );
    assert_close(
        &row_of(&page, "under")["estimated_cost"],
        900.0 * 2.0 / 1e6 + 200.0 * 4.0 / 1e6,
        "standard rates below the threshold",
    );
    let report = service.json("/api/usage").await;
    assert_close(
        &model_of(&report, "pi", "long-model")["estimated_cost"],
        0.005604 + 0.0026,
        "both requests summed",
    );
}

/// Currencies are preserved separately and never added together; a zero reported charge is
/// different from a missing price.
#[tokio::test]
async fn currencies_stay_separate_and_zero_charge_differs_from_unpriced() {
    let (_dir, service, store) = start_fixture().await;
    put_prices(
        &service,
        json!([
            {
                "model": "eur-model",
                "input": 2.0,
                "output": 0.0,
                "cache_read": 0.0,
                "cache_write": 0.0,
                "currency": "EUR"
            },
            {
                "model": "usd-model",
                "input": 2.0,
                "output": 0.0,
                "cache_read": 0.0,
                "cache_write": 0.0
            }
        ]),
    )
    .await;
    let million = json!({
        "prompt_tokens": 1000000,
        "completion_tokens": 0,
        "prompt_tokens_details": { "cached_tokens": 0 }
    });
    for (request_id, model) in [("eur", "eur-model"), ("usd", "usd-model")] {
        let mut id = identity("pi", "pi-cur", request_id, AT);
        id.model = Some(model.into());
        assert!(record(&store, &id, Provider::OpenAi, &million));
    }
    let report = service.json("/api/usage").await;
    let engine = engine_of(&report, "pi");
    assert!(
        engine["estimated_cost"].is_null(),
        "USD and EUR are not added: {engine}"
    );
    assert!(engine["cost_currency"].is_null());
    let currencies = engine["costs_by_currency"].as_array().unwrap();
    assert_eq!(currencies.len(), 2, "one row per currency: {engine}");
    let eur = currencies
        .iter()
        .find(|row| row["currency"] == "EUR")
        .unwrap();
    assert_close(&eur["estimated_cost"], 2.0, "EUR estimate");
    let usd = currencies
        .iter()
        .find(|row| row["currency"] == "USD")
        .unwrap();
    assert_close(&usd["estimated_cost"], 2.0, "USD estimate");
    assert_eq!(model_of(&report, "pi", "eur-model")["cost_currency"], "EUR");

    // Zero reported charge is a known free charge, not an unpriced request.
    let zero = json!({
        "prompt_tokens": 100,
        "completion_tokens": 0,
        "prompt_tokens_details": { "cached_tokens": 0 },
        "cost": { "total": 0.0, "currency": "USD" }
    });
    let mut zero_id = identity("pi", "pi-cur", "free", AT);
    zero_id.model = Some("free-model".into());
    assert!(record(&store, &zero_id, Provider::OpenAi, &zero));
    let unknown = json!({
        "prompt_tokens": 100,
        "completion_tokens": 0,
        "prompt_tokens_details": { "cached_tokens": 0 }
    });
    let mut unknown_id = identity("pi", "pi-cur", "missing", AT);
    unknown_id.model = Some("unknown-model".into());
    assert!(record(&store, &unknown_id, Provider::OpenAi, &unknown));

    let report = service.json("/api/usage").await;
    let free = model_of(&report, "pi", "free-model");
    assert_eq!(free["pricing_source"], "reported");
    assert_close(&free["reported_cost"], 0.0, "a zero reported charge");
    assert!(free["estimated_cost"].is_null());
    assert_eq!(free["unpriced_tokens"], 0);
    let missing = model_of(&report, "pi", "unknown-model");
    assert_eq!(missing["pricing_source"], "unpriced");
    assert!(
        missing["reported_cost"].is_null(),
        "missing price is not a zero charge"
    );
    assert!(missing["estimated_cost"].is_null());
    assert_eq!(missing["unpriced_tokens"], 100);
    let page = service.json("/api/usage/requests").await;
    assert_close(
        &row_of(&page, "free")["reported_cost"],
        0.0,
        "zero reported",
    );
    assert_eq!(row_of(&page, "free")["pricing_source"], "reported");
    assert_eq!(row_of(&page, "missing")["pricing_source"], "unpriced");
}

/// A timezone-offset timestamp lands on its UTC day; a stream that is interrupted keeps the
/// usage the provider supplied, while a stream that supplied none stays unknown.
#[test]
fn timezone_rollover_and_interrupted_streams_are_not_zero_or_lost() {
    // 00:30 at +11:00 is still the previous UTC day.
    assert_eq!(
        utc_day("2026-12-11T00:30:00+11:00").as_deref(),
        Some("2026-12-10")
    );
    let mut id = identity("claude", "claude-work", "tz-1", "2026-12-11T00:30:00+11:00");
    id.day = String::new();
    let parsed = parse_usage(
        Provider::Anthropic,
        &json!({ "input_tokens": 10, "output_tokens": 5 }),
    )
    .unwrap();
    let row = ledger_request_from_parsed(&id, Provider::Anthropic, &parsed);
    assert_eq!(row.day, "2026-12-10", "UTC day, not local day");
    assert_eq!(row.at, "2026-12-11T00:30:00+11:00");

    // Interrupted Anthropic stream: message_start arrived, no message_delta before failure.
    let mut stream = UsageStream::new(Provider::Anthropic);
    assert!(stream.observe(&json!({
        "type": "message_start",
        "message": { "usage": {
            "input_tokens": 120,
            "cache_read_input_tokens": 40,
            "output_tokens": 1
        } }
    })));
    let interrupted = stream
        .finish()
        .expect("supplied usage survives an interrupted stream");
    assert_eq!(interrupted.tokens.input, Some(120));
    assert_eq!(interrupted.tokens.cache_read, Some(40));
    assert_eq!(interrupted.tokens.total(), Some(161));

    // A failed request that supplied usage keeps it.
    let mut failed = UsageStream::new(Provider::Anthropic);
    assert!(failed.observe(&json!({
        "type": "error",
        "error": { "type": "overloaded_error" },
        "usage": { "input_tokens": 100, "output_tokens": 10 }
    })));
    let kept = failed
        .finish()
        .expect("failure usage is preserved when supplied");
    assert_eq!(kept.tokens.total(), Some(110));

    // A stream with no usage at all is unknown, never a zero-token request.
    let mut empty = UsageStream::new(Provider::OpenAi);
    assert!(!empty.observe(&json!({ "choices": [{ "delta": { "content": "x" } }] })));
    assert!(empty.finish().is_none(), "no usage means unknown, not zero");
}

/// Older history (a local history scan with no request-level rows) is kept and labelled
/// incomplete; request-level rows recorded later are added alongside it without rewriting.
#[tokio::test]
async fn older_history_is_kept_and_visibly_incomplete() {
    let dir = TempDir::new();
    let claude = dir.path().join("claude-home");
    std::fs::create_dir_all(claude.join("projects/p")).unwrap();
    std::fs::write(
        claude.join("projects/p/s.jsonl"),
        r#"{"timestamp":"2026-12-09T10:00:00Z","message":{"id":"old-1","model":"claude-sonnet-4-5","usage":{"input_tokens":400,"cache_read_input_tokens":600,"output_tokens":200}}}"#,
    )
    .unwrap();
    let service = support::Service::start(&dir.path().join("data"), isolated_env(&dir));
    let store = Store::open(&dir.path().join("data/orbyn.sqlite3"), "fixture").unwrap();

    let report = service.json("/api/usage").await;
    let engine = engine_of(&report, "claude");
    assert_eq!(
        engine_tokens(&engine),
        1200,
        "aggregate history is preserved"
    );
    assert!(
        engine["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note
                .as_str()
                .unwrap()
                .contains("Local history is aggregated")),
        "older aggregate history is labelled partial: {engine}"
    );
    let page = service.json("/api/usage/requests").await;
    assert_eq!(
        page["requests"].as_array().unwrap().len(),
        0,
        "older aggregate history has no request-level rows; the gap is visible: {page}"
    );

    // A new request-level row is added without rewriting the older aggregate.
    let mut id = identity("claude", "claude", "after-upgrade", "2026-12-10T01:00:00Z");
    id.model = Some("claude-sonnet-4-5".into());
    assert!(record(
        &store,
        &id,
        Provider::Anthropic,
        &json!({
            "input_tokens": 100,
            "output_tokens": 0,
            "model": "claude-sonnet-4-5"
        })
    ));
    let report = service.json("/api/usage").await;
    let engine = engine_of(&report, "claude");
    assert_eq!(engine_tokens(&engine), 1300);
    let account = engine["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["account"] == "claude")
        .expect("the history aggregate and the new request share the default account");
    assert_eq!(account["tokens"], 1300);
    let page = service.json("/api/usage/requests").await;
    assert_eq!(page["requests"].as_array().unwrap().len(), 1);
}

/// A request marked as included in local history counts once while the scan covers its day,
/// and is counted with a coverage note when the scan has no entry for that day.
#[tokio::test]
async fn included_history_requests_count_once_only_when_the_scan_covers_their_day() {
    let dir = TempDir::new();
    let claude = dir.path().join("claude-home");
    std::fs::create_dir_all(claude.join("projects/p")).unwrap();
    std::fs::write(
        claude.join("projects/p/s.jsonl"),
        r#"{"timestamp":"2026-12-09T10:00:00Z","message":{"id":"old-1","model":"claude-sonnet-4-5","usage":{"input_tokens":400,"cache_read_input_tokens":600,"output_tokens":200}}}"#,
    )
    .unwrap();
    let service = support::Service::start(&dir.path().join("data"), isolated_env(&dir));
    let store = Store::open(&dir.path().join("data/orbyn.sqlite3"), "fixture").unwrap();

    // The scan covers 2026-12-09, so this stored request is the same call as its history.
    let mut covered = identity("claude", "claude", "covered", "2026-12-09T12:00:00Z");
    covered.overlap = Some("included_in_history".into());
    assert!(record(
        &store,
        &covered,
        Provider::Anthropic,
        &json!({
            "input_tokens": 500,
            "output_tokens": 0,
            "model": "claude-sonnet-4-5"
        })
    ));
    let report = service.json("/api/usage").await;
    let engine = engine_of(&report, "claude");
    assert_eq!(
        engine_tokens(&engine),
        1200,
        "history counts the call once, not history + stored request: {engine}"
    );
    let contributions = engine["contributions"].as_array().unwrap();
    assert_eq!(contributions.len(), 1, "{engine}");
    assert_eq!(contributions[0]["relation"], "included_in_history");
    assert_eq!(contributions[0]["tokens"], 500);
    assert!(
        engine["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note
                .as_str()
                .unwrap()
                .contains("already counted by local history")),
        "the contribution is labelled: {engine}"
    );
    let page = service.json("/api/usage/requests").await;
    let rows = page["requests"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["harness"], "claude");
    assert_eq!(rows[0]["overlap"], "included_in_history");
    assert_eq!(rows[0]["billable"], false);

    // The scan has no entry for 2026-12-10: that stored request is counted, and labelled.
    let mut uncovered = identity("claude", "claude", "uncovered", "2026-12-10T12:00:00Z");
    uncovered.overlap = Some("included_in_history".into());
    assert!(record(
        &store,
        &uncovered,
        Provider::Anthropic,
        &json!({
            "input_tokens": 700,
            "output_tokens": 0,
            "model": "claude-sonnet-4-5"
        })
    ));
    let report = service.json("/api/usage").await;
    let engine = engine_of(&report, "claude");
    assert_eq!(engine_tokens(&engine), 1900, "{engine}");
    assert_eq!(engine["contributions"].as_array().unwrap().len(), 1);
    assert!(
        engine["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note
                .as_str()
                .unwrap()
                .contains("Stored request usage on 2026-12-10 is counted because the local history scan has no entry")),
        "the uncovered history day is labelled: {engine}"
    );
    let account = engine["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["account"] == "claude")
        .expect("the stored requests and history share the default account");
    assert_eq!(account["tokens"], 1900);
    let page = service.json("/api/usage/requests").await;
    assert_eq!(page["requests"].as_array().unwrap().len(), 2);
}
