use std::collections::BTreeMap;

use orbyn_contracts::{EngineLimits, LimitWindow, ModelAlias, ModelPrice};
use serde_json::{Value, json};

use super::limits::{limit_windows, pool_windows};
use super::scan::ScanOutcome;
use super::summarize::{model_usage, period_start, summarize};
use super::*;
use crate::util::parse_time;

fn lines(items: &[&str]) -> std::io::Cursor<Vec<u8>> {
    std::io::Cursor::new(items.join("\n").into_bytes())
}

#[test]
fn windows_pool_by_length_and_keep_the_worst_number() {
    let report = |percent: f64, resets: i64| {
        json!({ "rateLimits": { "primary": {
            "usedPercent": percent, "windowDurationMins": 300, "resetsAt": resets,
        }}})
    };
    let limits = |engine: &str, report: Value| EngineLimits {
        engine: engine.into(),
        checked_at: String::new(),
        windows: limit_windows(&report),
        plan: None,
        billed_cents: None,
        credential_fingerprint: None,
        zero_spend_cap: None,
        retained_last_good: None,
        limits: report,
    };
    let pooled = pool_windows(&[
        limits("a", report(10.0, 2_000_000_000)),
        limits("b", report(60.0, 1_900_000_000)),
    ]);
    assert_eq!(pooled.len(), 1);
    assert_eq!(pooled[0].label, "5 hours");
    assert_eq!(pooled[0].used_percent, 60.0);
    assert_eq!(pooled[0].engines, ["a", "b"]);
    assert_eq!(
        parse_time(pooled[0].resets_at.as_ref().unwrap()),
        Some(1_900_000_000)
    );
    assert!(limit_windows(&json!({ "other": 1 })).is_empty());
}

#[test]
fn scoped_windows_keep_one_engine_in_a_shared_pool() {
    let report = json!({ "windows": [
        { "id": "seven_day", "label": "Weekly", "used_percent": 20.0, "window_minutes": 10080, "resets_at": null },
        { "id": "model:Example", "label": "Weekly · Example", "used_percent": 70.0, "window_minutes": 10080, "resets_at": null }
    ] });
    let pooled = pool_windows(&[EngineLimits {
        engine: "claude".into(),
        checked_at: String::new(),
        windows: limit_windows(&report),
        plan: None,
        billed_cents: None,
        credential_fingerprint: None,
        zero_spend_cap: None,
        retained_last_good: None,
        limits: report,
    }]);
    assert_eq!(pooled.len(), 1);
    assert_eq!(pooled[0].used_percent, 70.0);
    assert_eq!(pooled[0].engines, ["claude"]);
    assert!(pooled[0].resets_at.is_none());
}

#[test]
fn unknown_lengths_do_not_pool_unrelated_windows() {
    let engine = |id: &str, labels: &[&str]| EngineLimits {
        engine: id.into(),
        checked_at: String::new(),
        plan: None,
        billed_cents: None,
        credential_fingerprint: None,
        zero_spend_cap: None,
        retained_last_good: None,
        limits: Value::Null,
        windows: labels
            .iter()
            .enumerate()
            .map(|(index, label)| LimitWindow {
                id: index.to_string(),
                label: (*label).into(),
                used_percent: 20.0,
                window_minutes: None,
                resets_at: None,
                kind: None,
                model_ids: None,
                provider_ids: None,
            })
            .collect(),
    };
    let pooled = pool_windows(&[
        engine("codex", &["Window"]),
        engine("claude", &["Monthly spend"]),
    ]);
    assert_eq!(pooled.len(), 2);
    assert_eq!(pooled[0].label, "Window");
    assert_eq!(pooled[0].engines, ["codex"]);
    assert_eq!(pooled[1].label, "Monthly spend");
    assert_eq!(pooled[1].engines, ["claude"]);

    let pooled = pool_windows(&[engine("claude", &["Window", "Window"])]);
    assert_eq!(
        pooled.len(),
        2,
        "a shared label does not establish a shared budget"
    );
    assert!(
        pooled
            .iter()
            .all(|window| window.window_minutes.is_none() && window.engines == ["claude"])
    );
}

#[test]
fn a_period_keeps_only_its_days() {
    let mut totals = FileTotals::new();
    let tokens = Tokens {
        input: 5,
        ..Tokens::default()
    };
    totals.insert(
        ("2000-01-01".into(), "m".into(), STANDARD_TIER.into()),
        tokens,
    );
    totals.insert((period_start(1), "m".into(), STANDARD_TIER.into()), tokens);
    let settings = crate::store::default_settings();
    let scan = ScanOutcome {
        status: "scanned".to_owned(),
        scanned: 1,
        skipped: 0,
        totals,
        reported_costs: Default::default(),
        history_path: None,
    };
    let usage = summarize("claude", &scan, &settings, Some(&period_start(7)));
    assert_eq!(usage.days.len(), 1);
    assert_eq!(usage.models[0].input_tokens, 5);
    assert_eq!(
        summarize("claude", &scan, &settings, None).models[0].input_tokens,
        10
    );
}

#[test]
fn prices_follow_aliases_and_an_unpriced_model_has_no_cost() {
    let mut settings = crate::store::default_settings();
    settings.model_prices = vec![ModelPrice {
        model: "base".into(),
        input: 2.0,
        output: 10.0,
        cache_read: 1.0,
        cache_write: 0.0,
        tier: None,
        ..ModelPrice::default()
    }];
    settings.model_aliases = vec![ModelAlias {
        model: "base-2026".into(),
        counts_as: "base".into(),
    }];
    let mut totals = FileTotals::new();
    let tokens = Tokens {
        input: 1_000_000,
        output: 1_000_000,
        cache_read: 1_000_000,
        cache_write: 0,
    };
    totals.insert(
        ("d".into(), "base-2026".into(), STANDARD_TIER.into()),
        tokens,
    );
    totals.insert(("d".into(), "mystery".into(), STANDARD_TIER.into()), tokens);
    let scan = ScanOutcome {
        status: "scanned".into(),
        scanned: 1,
        skipped: 0,
        totals,
        reported_costs: Default::default(),
        history_path: None,
    };
    let usage = summarize("x", &scan, &settings, None);
    assert_eq!(usage.models[0].model, "base");
    assert_eq!(usage.models[0].estimated_cost, Some(13.0));
    assert_eq!(usage.models[1].estimated_cost, None);
    assert_eq!(usage.days[0].tokens, 6_000_000);
    assert_eq!(
        usage.models[0].days.len(),
        1,
        "each model keeps its own trend"
    );
    assert_eq!(usage.models[0].days[0].tokens, 3_000_000);
    assert_eq!(
        usage.days[0].estimated_cost,
        Some(13.0),
        "the priced part of the day"
    );
    assert_eq!(usage.models[1].days[0].estimated_cost, None);
}

#[test]
fn tiers_come_from_history_and_are_priced_only_by_their_own_rate() {
    let claude = scan_claude(lines(&[
        r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"a","model":"m","usage":{"input_tokens":10,"speed":"standard","service_tier":"standard"}}}"#,
        r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"b","model":"m","usage":{"input_tokens":20,"speed":"fast","service_tier":"standard"}}}"#,
        r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"c","model":"m","usage":{"input_tokens":30,"service_tier":"priority"}}}"#,
        r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"d","model":"m","usage":{"input_tokens":40,"service_tier":"mystery"}}}"#,
    ]));
    let tiers: Vec<&str> = claude.keys().map(|(_, _, tier)| tier.as_str()).collect();
    assert_eq!(tiers, ["fast", "other", "priority", "standard"]);

    let codex = scan_codex(lines(&[
        r#"{"type":"turn_context","payload":{"model":"g","service_tier":"fast"}}"#,
        r#"{"timestamp":"2026-10-30T02:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":5},"last_token_usage":{"input_tokens":5}}}}"#,
    ]));
    assert!(codex.contains_key(&("2026-10-30".into(), "g".into(), "fast".into())));

    let mut settings = crate::store::default_settings();
    let price = |tier: Option<&str>, input: f64| ModelPrice {
        model: "m".into(),
        input,
        output: 0.0,
        cache_read: 0.0,
        cache_write: 0.0,
        tier: tier.map(str::to_owned),
        ..ModelPrice::default()
    };
    let million = |input: u64| Tokens {
        input: input * 1_000_000,
        output: 1_000_000,
        ..Tokens::default()
    };
    settings.model_prices = vec![price(None, 1.0), price(Some("fast"), 6.0)];
    let mut tiers = BTreeMap::new();
    tiers.insert("standard".to_owned(), million(1));
    tiers.insert("fast".to_owned(), million(2));
    tiers.insert("priority".to_owned(), million(3));
    let usage = model_usage("claude", "m".into(), tiers, BTreeMap::new(), &settings);
    assert_eq!(usage.estimated_cost, Some(13.0));
    let split = usage.cost_split.unwrap();
    assert_eq!((split.input, split.output), (13.0, 0.0));
    assert_eq!(
        usage.unpriced_tokens, 4_000_000,
        "priority has no rate of its own"
    );
    let priority = usage
        .tiers
        .iter()
        .find(|tier| tier.tier == "priority")
        .unwrap();
    assert_eq!(priority.estimated_cost, None);
    assert_eq!(
        usage
            .tiers
            .iter()
            .find(|tier| tier.tier == "fast")
            .unwrap()
            .estimated_cost,
        Some(12.0)
    );
}
