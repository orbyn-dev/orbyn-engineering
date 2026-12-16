use std::collections::HashSet;

use serde_json::{Value, json};

use super::scan::{EngineProgress, Scan, ScanCache, jsonl_files, scan_root};
use super::scanners::{Inference, day_of_micros};
use super::*;

fn lines(items: &[&str]) -> std::io::Cursor<Vec<u8>> {
    std::io::Cursor::new(items.join("\n").into_bytes())
}

fn only(totals: &FileTotals) -> Tokens {
    assert_eq!(totals.len(), 1, "{totals:?}");
    *totals.values().next().unwrap()
}

#[test]
fn claude_counts_a_streamed_message_once_with_its_final_numbers() {
    let totals = scan_claude(lines(&[
        r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"m1","model":"opus","usage":{"input_tokens":5,"output_tokens":1}}}"#,
        r#"{"timestamp":"2026-10-30T01:00:01Z","message":{"id":"m1","model":"opus","usage":{"input_tokens":5,"output_tokens":9,"cache_read_input_tokens":3,"cache_creation_input_tokens":2}}}"#,
        "not json with \"usage\" in it",
        r#"{"message":{"usage":{"input_tokens":100}}}"#,
    ]));
    assert_eq!(
        only(&totals),
        Tokens {
            input: 5,
            output: 9,
            cache_read: 3,
            cache_write: 2
        }
    );
    assert!(totals.contains_key(&(
        "2026-10-30".to_owned(),
        "opus".to_owned(),
        "standard".to_owned()
    )));
}

#[test]
fn codex_skips_repeated_totals_and_moves_cached_input_out() {
    let event = |total: u64| {
        format!(
            r#"{{"timestamp":"2026-10-30T02:00:00Z","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"total_tokens":{total}}},"last_token_usage":{{"input_tokens":100,"cached_input_tokens":40,"output_tokens":7}}}}}}}}"#
        )
    };
    let context = r#"{"type":"turn_context","payload":{"model":"gpt-x"}}"#;
    let empty = r#"{"type":"event_msg","payload":{"type":"token_count","info":null}}"#;
    let (a, b) = (event(107), event(214));
    let totals = scan_codex(lines(&[context, empty, &a, &a, &b]));
    assert_eq!(
        only(&totals),
        Tokens {
            input: 120,
            output: 14,
            cache_read: 80,
            cache_write: 0
        }
    );
    assert!(totals.contains_key(&(
        "2026-10-30".to_owned(),
        "gpt-x".to_owned(),
        "standard".to_owned()
    )));
}

#[test]
fn only_jsonl_files_are_considered() {
    let dir = crate::testing::TempDir::new();
    let nested = dir.path().join("a/b");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("s.jsonl"), "").unwrap();
    std::fs::write(nested.join("auth.json"), "").unwrap();
    std::fs::write(nested.join(".credentials.json"), "").unwrap();
    let mut found = Vec::new();
    jsonl_files(dir.path(), None, &mut found);
    assert_eq!(found, [nested.join("s.jsonl")]);
}

/// A Muse transcript entry as Muse writes it: microsecond `recorded_at`, an
/// inclusive usage block, and either a model name or a model object.
fn muse_entry(id: &str, recorded_at: u64, event: Value) -> Value {
    json!({
        "schema_version": 1,
        "record_type": "event",
        "payload_type": "runtime.session",
        "payload_schema_version": 1,
        "id": id,
        "recorded_at": recorded_at,
        "stream": { "kind": "session", "id": "session-1" },
        "payload": { "source_run_record_id": "inference-1", "event": event },
    })
}

fn muse_rows(entries: &[Value]) -> Vec<Inference> {
    let text = entries
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    scan_muse(std::io::Cursor::new(text.into_bytes()))
}

#[test]
fn muse_counts_a_finished_inference_once_with_its_inclusive_counters() {
    // The microsecond stamp is T3's own usage fixture for this record shape.
    let rows = muse_rows(&[
        muse_entry(
            "envelope-1",
            1_785_578_400_123_456,
            json!({
                "kind": "model_completed",
                "model": "muse-wonder-full-1.0",
                "usage": {
                    "input_tokens": 100,
                    "cached_tokens": 60,
                    "cache_read_tokens": 60,
                    "cache_write_tokens": 10,
                    "output_tokens": 20,
                    "reasoning_tokens": 8,
                },
            }),
        ),
        muse_entry(
            "envelope-2",
            1_785_578_400_123_456,
            json!({
                "kind": "automated_review_completed",
                "model": { "model_id": "review-model", "provider_id": "meta" },
                "usage": { "input_tokens": 100, "cached_input_tokens": 60, "output_tokens": 20 },
            }),
        ),
    ]);
    assert_eq!(
        rows[0],
        (
            "inference-1".to_owned(),
            "2026-08-01".to_owned(),
            "muse-wonder-full-1.0".to_owned(),
            Tokens {
                input: 30,
                output: 20,
                cache_read: 60,
                cache_write: 10,
            },
        )
    );
    assert_eq!(rows[1].2, "review-model");
    assert_eq!(
        rows[1].3,
        Tokens {
            input: 40,
            output: 20,
            cache_read: 60,
            cache_write: 0,
        }
    );
}

#[test]
fn muse_ignores_lines_that_are_not_a_supported_finished_inference() {
    let event = |kind: &str, usage: Value| json!({ "kind": kind, "model": "m", "usage": usage });
    let mut entries = vec![
        muse_entry(
            "kept",
            1_785_578_400_000_000,
            event("model_completed", json!({ "input_tokens": 5 })),
        ),
        // Not a record at all, or not the shape a token total comes from.
        json!({ "record_type": "event" }),
        json!("a string is not a record"),
        muse_entry(
            "x",
            1_785_578_400_000_000,
            event("workflow_completed", json!({ "input_tokens": 5 })),
        ),
        muse_entry(
            "x",
            1_785_578_400_000_000,
            event("usage_summary", json!({ "input_tokens": 5 })),
        ),
        // A record whose counters cannot prove any spend.
        muse_entry(
            "x",
            1_785_578_400_000_000,
            event("model_completed", json!({})),
        ),
        muse_entry(
            "x",
            1_785_578_400_000_000,
            event(
                "model_completed",
                json!({ "input_tokens": -5, "output_tokens": "20" }),
            ),
        ),
    ];
    let mut unsupported = muse_entry(
        "x",
        1_785_578_400_000_000,
        event("model_completed", json!({ "input_tokens": 5 })),
    );
    unsupported["schema_version"] = json!(2);
    entries.push(unsupported);
    let mut wrong_stream = muse_entry(
        "x",
        1_785_578_400_000_000,
        event("model_completed", json!({ "input_tokens": 5 })),
    );
    wrong_stream["stream"]["kind"] = json!("run");
    entries.push(wrong_stream);
    let mut no_model = muse_entry(
        "x",
        1_785_578_400_000_000,
        event("model_completed", json!({ "input_tokens": 5 })),
    );
    no_model["payload"]["event"]
        .as_object_mut()
        .unwrap()
        .remove("model");
    entries.push(no_model);

    let rows = muse_rows(&entries);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0, "inference-1");
    assert_eq!(rows[0].1, "2026-08-01");
    assert_eq!(rows[0].2, "m");
    assert_eq!(rows[0].3.input, 5);
}

#[test]
fn muse_counts_a_copied_inference_once_across_session_logs() {
    let row = (
        "inference-1".to_owned(),
        "2026-08-01".to_owned(),
        "m".to_owned(),
        Tokens {
            input: 5,
            ..Tokens::default()
        },
    );
    let mut combined = FileTotals::new();
    let mut counted = HashSet::new();
    Scan::Inferences(vec![row.clone()]).add(&mut combined, &mut counted);
    Scan::Inferences(vec![row]).add(&mut combined, &mut counted);
    assert_eq!(only(&combined).input, 5);
    assert!(combined.contains_key(&(
        "2026-08-01".to_owned(),
        "m".to_owned(),
        STANDARD_TIER.to_owned()
    )));
}

#[test]
fn muse_reads_only_session_logs_and_a_missing_home_reports_nothing() {
    let dir = crate::testing::TempDir::new();
    let nested = dir.path().join("2026/08/01/session-1");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("session.jsonl"), "{not json\n").unwrap();
    std::fs::write(nested.join("telemetry.jsonl"), "").unwrap();
    let mut found = Vec::new();
    jsonl_files(dir.path(), Some("session.jsonl"), &mut found);
    assert_eq!(found, [nested.join("session.jsonl")]);
    assert!(
        scan_muse(
            std::fs::File::open(&found[0])
                .map(std::io::BufReader::new)
                .unwrap()
        )
        .is_empty(),
        "a malformed log is not a panic and not usage"
    );
    let mut missing = Vec::new();
    jsonl_files(
        &dir.path().join("absent"),
        Some("session.jsonl"),
        &mut missing,
    );
    assert!(missing.is_empty());
}

#[test]
fn a_muse_inference_with_no_day_is_dropped_rather_than_dated() {
    assert_eq!(
        day_of_micros(1_785_578_400_123_456).as_deref(),
        Some("2026-08-01")
    );
    assert_eq!(day_of_micros(0).as_deref(), Some("1970-01-01"));
    assert_eq!(day_of_micros(u64::MAX), None);
}

#[test]
fn pi_scanner_reads_token_variants_skips_non_assistant_and_deduplicates_forks() {
    let dir = crate::testing::TempDir::new();
    let file_a = dir.path().join("fork_a.jsonl");
    let file_b = dir.path().join("fork_b.jsonl");
    std::fs::write(
        &file_a,
        [
            r#"{"type":"session","version":3,"id":"s1","cwd":"/work"}"#,
            r#"{"type":"message","id":"u1","timestamp":"2026-12-01T10:00:00Z","message":{"role":"user","usage":{"input":999}}}"#,
            r#"{"type":"message","id":"m1","timestamp":"2026-12-01T10:00:05Z","message":{"role":"assistant","model":"claude-sonnet-4","usage":{"input":10,"output":20,"cacheRead":30,"cacheWrite":40}}}"#,
            r#"{"type":"message","id":"zero","timestamp":"2026-12-01T10:00:06Z","message":{"role":"assistant","model":"m","usage":{"input":0,"output":0}}}"#,
            r#"{"type":"message","timestamp":"2026-12-02T11:00:00Z","message":{"role":"assistant","usage":{"inputTokens":5,"outputTokens":6,"cachedInputTokens":7,"cacheWriteTokens":8}}}"#,
        ]
        .join("\n"),
    )
    .unwrap();
    std::fs::write(
        &file_b,
        [
            // Fork copied `m1` with the same entry id, plus a new message using snake_case counters.
            r#"{"type":"message","id":"m1","timestamp":"2026-12-01T10:00:05Z","message":{"role":"assistant","model":"claude-sonnet-4","usage":{"input":10,"output":20,"cacheRead":30,"cacheWrite":40}}}"#,
            r#"{"type":"message","timestamp":"2026-12-03T12:00:00Z","message":{"role":"assistant","model":"gpt-5","usage":{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":3,"cache_creation_input_tokens":4}}}"#,
        ]
        .join("\n"),
    )
    .unwrap();

    let progress = EngineProgress::default();
    let mut cache = ScanCache::default();
    let (status, scanned, skipped, totals, _) = scan_root(
        Engine::Pi,
        dir.path(),
        &mut cache,
        None,
        &progress,
        &mut || {},
    );
    assert_eq!(status, "scanned");
    assert_eq!((scanned, skipped), (2, 0));
    assert_eq!(
        totals.get(&(
            "2026-12-01".into(),
            "claude-sonnet-4".into(),
            "standard".into()
        )),
        Some(&Tokens {
            input: 10,
            output: 20,
            cache_read: 30,
            cache_write: 40,
        }),
        "forked m1 must only count once"
    );
    assert_eq!(
        totals.get(&("2026-12-02".into(), "unknown".into(), "standard".into())),
        Some(&Tokens {
            input: 5,
            output: 6,
            cache_read: 7,
            cache_write: 8,
        }),
        "missing model defaults to unknown and fallback key uses file_stem:line_idx"
    );
    assert_eq!(
        totals.get(&("2026-12-03".into(), "gpt-5".into(), "standard".into())),
        Some(&Tokens {
            input: 1,
            output: 2,
            cache_read: 3,
            cache_write: 4,
        })
    );
}

#[test]
fn pi_scanner_parses_all_record_types_response_model_provider_cost_and_composite_dedupe() {
    use orbyn_contracts::ModelPrice;

    use super::scan::scan_root_with_costs;
    use super::scanners::scan_pi_records_with_stem;
    use super::summarize::{Entry, Source, summarize_entries};

    let dir = crate::testing::TempDir::new();
    let file_a = dir.path().join("session_a.jsonl");
    let file_b = dir.path().join("session_b.jsonl");
    std::fs::write(
        &file_a,
        [
            r#"{"type":"session","id":"sess-1","cwd":"/work"}"#,
            // Assistant with responseModel + provider + usage.cost.total
            r#"{"type":"message","id":"e1","timestamp":"2026-12-10T10:00:00Z","message":{"role":"assistant","provider":"anthropic","model":"claude-sonnet-4","responseModel":"claude-sonnet-4-20260514","usage":{"input":100,"output":50,"cacheRead":20,"cacheWrite":10,"cost":{"total":0.042}}}}"#,
            // toolResult without model -> "Tools/summaries"
            r#"{"type":"message","id":"e2","timestamp":"2026-12-10T10:01:00Z","message":{"role":"toolResult","usage":{"input":15,"output":5,"cost":{"total":0.005}}}}"#,
            // standalone type == "usage" record (already provider-prefixed model)
            r#"{"type":"usage","id":"e3","timestamp":"2026-12-10T10:02:00Z","provider":"openai","model":"openai/gpt-5","usage":{"input":200,"output":40}}"#,
            // compaction record
            r#"{"type":"compaction","id":"e4","timestamp":"2026-12-10T10:03:00Z","usage":{"input":30,"output":10,"cost":{"total":0.002}}}"#,
            // branch_summary record
            r#"{"type":"branch_summary","id":"e5","timestamp":"2026-12-10T10:04:00Z","usage":{"input":25,"output":5}}"#,
            // Same short id `e1` with a DIFFERENT timestamp must NOT collide
            r#"{"type":"message","id":"e1","timestamp":"2026-12-10T11:00:00Z","message":{"role":"assistant","provider":"anthropic","model":"claude-sonnet-4","responseModel":"claude-sonnet-4-20260514","usage":{"input":10,"output":5,"cost":{"total":0.008}}}}"#,
        ]
        .join("\n"),
    )
    .unwrap();
    // Forked file repeats exact (id, timestamp, model) for e1 -> must deduplicate
    std::fs::write(
        &file_b,
        r#"{"type":"message","id":"e1","timestamp":"2026-12-10T10:00:00Z","message":{"role":"assistant","provider":"anthropic","model":"claude-sonnet-4","responseModel":"claude-sonnet-4-20260514","usage":{"input":100,"output":50,"cacheRead":20,"cacheWrite":10,"cost":{"total":0.042}}}}"#,
    )
    .unwrap();

    // Verify exact composite dedupe key format: ["pi", id, timestamp, model]
    let records = scan_pi_records_with_stem(
        std::io::BufReader::new(std::fs::File::open(&file_a).unwrap()),
        "session_a",
    );
    assert_eq!(
        records[0].key,
        r#"["pi","e1","2026-12-10T10:00:00Z","anthropic/claude-sonnet-4-20260514"]"#
    );
    assert_eq!(records[0].reported_cost, Some(0.042));

    let progress = EngineProgress::default();
    let mut cache = ScanCache::default();
    let outcome = scan_root_with_costs(
        Engine::Pi,
        dir.path(),
        &mut cache,
        None,
        &progress,
        &mut || {},
    );
    assert_eq!((outcome.scanned, outcome.skipped), (2, 0));

    let sonnet_key = (
        "2026-12-10".to_owned(),
        "anthropic/claude-sonnet-4-20260514".to_owned(),
        "standard".to_owned(),
    );
    assert_eq!(
        outcome.totals.get(&sonnet_key),
        Some(&Tokens {
            input: 110,
            output: 55,
            cache_read: 20,
            cache_write: 10,
        }),
        "forked e1 deduplicated, distinct timestamp e1 preserved"
    );
    let sonnet_cost = outcome.reported_costs.get(&sonnet_key).unwrap().cost;
    assert!((sonnet_cost - 0.050).abs() < 1e-9, "got {sonnet_cost}");

    // toolResult + compaction + branch_summary all land under "Tools/summaries"
    // (e2 + e4 have reported cost; e5 is uncosted -> mixed bucket!).
    let tools_key = (
        "2026-12-10".to_owned(),
        "Tools/summaries".to_owned(),
        "standard".to_owned(),
    );
    assert_eq!(
        outcome.totals.get(&tools_key),
        Some(&Tokens {
            input: 70,
            output: 20,
            cache_read: 0,
            cache_write: 0,
        })
    );
    let tools_reported = outcome.reported_costs.get(&tools_key).unwrap();
    assert!((tools_reported.cost - 0.007).abs() < 1e-9);
    assert_eq!(
        tools_reported.tokens.total(),
        60,
        "e2(20) + e4(40) costed; e5(30) uncosted"
    );

    // type == "usage" with already-prefixed provider/model is not double-prefixed
    let gpt_key = (
        "2026-12-10".to_owned(),
        "openai/gpt-5".to_owned(),
        "standard".to_owned(),
    );
    assert_eq!(
        outcome.totals.get(&gpt_key),
        Some(&Tokens {
            input: 200,
            output: 40,
            cache_read: 0,
            cache_write: 0,
        })
    );

    // Summarize prefers reported usage.cost.total over price table, and falls back to <rateModel> pricing.
    let mut settings = crate::store::default_settings();
    settings.model_prices = vec![
        ModelPrice {
            model: "claude-sonnet-4-20260514".into(),
            tier: None,
            input: 999.0,
            output: 999.0,
            cache_read: 0.0,
            cache_write: 0.0,
            ..ModelPrice::default()
        },
        ModelPrice {
            model: "gpt-5".into(),
            tier: None,
            input: 10.0,
            output: 20.0,
            cache_read: 0.0,
            cache_write: 0.0,
            ..ModelPrice::default()
        },
    ];
    let mut entries: Vec<Entry> = Vec::new();
    for (k @ (day, model, tier), tokens) in &outcome.totals {
        if let Some(reported) = outcome.reported_costs.get(k) {
            entries.push(Entry {
                day: day.clone(),
                model: model.clone(),
                tier: tier.clone(),
                tokens: reported.tokens,
                reported_cost: Some(reported.cost),
                ..Entry::default()
            });
            let uncosted = Tokens {
                input: tokens.input.saturating_sub(reported.tokens.input),
                output: tokens.output.saturating_sub(reported.tokens.output),
                cache_read: tokens.cache_read.saturating_sub(reported.tokens.cache_read),
                cache_write: tokens
                    .cache_write
                    .saturating_sub(reported.tokens.cache_write),
            };
            if uncosted.total() > 0 {
                entries.push(Entry {
                    day: day.clone(),
                    model: model.clone(),
                    tier: tier.clone(),
                    tokens: uncosted,
                    reported_cost: None,
                    ..Entry::default()
                });
            }
        } else {
            entries.push(Entry {
                day: day.clone(),
                model: model.clone(),
                tier: tier.clone(),
                tokens: *tokens,
                reported_cost: None,
                ..Entry::default()
            });
        }
    }
    // Also add an uncosted sonnet entry in the same (day, model, tier) bucket to verify mixed pricing.
    entries.push(Entry {
        day: "2026-12-10".into(),
        model: "anthropic/claude-sonnet-4-20260514".into(),
        tier: "standard".into(),
        tokens: Tokens {
            input: 1_000,
            output: 0,
            cache_read: 0,
            cache_write: 0,
        },
        reported_cost: None,
        ..Entry::default()
    });
    let usage = summarize_entries(
        "pi",
        Source {
            status: outcome.status,
            scanned: outcome.scanned,
            skipped: outcome.skipped,
            history_path: outcome.history_path,
        },
        entries.into_iter(),
        &settings,
        None,
    );
    let sonnet = usage
        .models
        .iter()
        .find(|m| m.model == "anthropic/claude-sonnet-4-20260514")
        .unwrap();
    // Reported cost is kept apart from the rate-card estimate for the uncosted tokens.
    assert!(
        (sonnet.estimated_cost.unwrap() - 0.999).abs() < 1e-9,
        "rate-card estimate covers the uncosted 1,000 input tokens: got {:?}",
        sonnet.estimated_cost
    );
    assert!(
        (sonnet.reported_cost.unwrap() - 0.050).abs() < 1e-9,
        "reported cost stays separate from the estimate"
    );
    assert_eq!(sonnet.pricing_source.as_deref(), Some("mixed"));
    assert_eq!(sonnet.unpriced_tokens, 0);

    let tools = usage
        .models
        .iter()
        .find(|m| m.model == "Tools/summaries")
        .unwrap();
    assert_eq!(tools.estimated_cost, None);
    assert!((tools.reported_cost.unwrap() - 0.007).abs() < 1e-9);
    assert_eq!(tools.pricing_source.as_deref(), Some("reported"));
    assert_eq!(tools.unpriced_tokens, 30);

    let gpt = usage
        .models
        .iter()
        .find(|m| m.model == "openai/gpt-5")
        .unwrap();
    let expected_gpt_cost = 200.0 / 1_000_000.0 * 10.0 + 40.0 / 1_000_000.0 * 20.0;
    assert!((gpt.estimated_cost.unwrap() - expected_gpt_cost).abs() < 1e-9);
    assert_eq!(gpt.reported_cost, None);
    assert_eq!(gpt.pricing_source.as_deref(), Some("rate_card"));
}
