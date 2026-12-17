use orbyn_contracts::{ModelPrice, UsageReport};
use serde_json::json;

use super::*;
use crate::account::usage_record::{
    MAX_RECORD_BYTES, SyncedEngineUsage, SyncedUsageEntry, UsageDeviceSnapshot, sanitize_device_id,
};
use crate::error::CoreError;

/// Cursor keeps no local history, so its spend comes from the account's billed events in the
/// store. No store, an empty store and a period with nothing in it are three states: the first
/// two have no row at all, and the third is a scanned engine of nothing.
#[tokio::test]
async fn a_billed_store_feeds_the_report_only_when_it_holds_events() {
    let dir = crate::testing::TempDir::new();
    let center = UsageCenter::new(dir.path()).unwrap();
    center.set_skip_local_files(true);
    let settings = crate::store::default_settings();
    let cursor_row = |report: &UsageReport| {
        report
            .engines
            .iter()
            .find(|row| row.engine == CURSOR)
            .cloned()
    };

    // No store at all, and a store that never recorded an event: no row, so no spend shown.
    assert!(cursor_row(&center.report(None, &settings, None).await.unwrap()).is_none());
    let store = crate::store::Store::open(&dir.path().join("orbyn.db"), "epoch-a").unwrap();
    assert!(cursor_row(&center.report(Some(&store), &settings, None).await.unwrap()).is_none());

    let events = crate::store::parse_billed_events(
        CURSOR,
        &json!({ "usageEventsDisplay": [{
            "timestamp": "1791691200000",
            "model": "claude-4.5",
            "conversationId": "conversation-a",
            "tokenUsage": {
                "inputTokens": 100,
                "cacheReadTokens": 900,
                "cacheWriteTokens": 0,
                "outputTokens": 40,
                "totalCents": 125,
            },
        }]}),
    );
    assert_eq!(store.record_billed_events(&events).unwrap().new, 1);

    // The events are on 2026-10-11. A one-day period that ends today holds none of them, which
    // is a scanned engine of nothing rather than no history.
    let past = center
        .report(Some(&store), &settings, Some(1))
        .await
        .unwrap();
    let row = cursor_row(&past).expect("a store with events reports the engine");
    assert_eq!(row.status, "scanned");
    assert!(row.models.is_empty(), "nothing in this period");

    let all = center.report(Some(&store), &settings, None).await.unwrap();
    let row = cursor_row(&all).expect("the engine is reported");
    assert_eq!(row.status, "scanned");
    assert_eq!(row.models.len(), 1);
    assert_eq!(row.models[0].model, "claude-4.5");
    assert_eq!(row.models[0].input_tokens, 100);
    assert_eq!(row.models[0].cache_read_tokens, 900);
    assert_eq!(row.models[0].output_tokens, 40);
    // One source of cost for every engine: the price table, which prices nothing here, so the
    // tokens are reported as unpriced rather than costed from the account's own cents. That is
    // the same answer the day row and the model row give.
    assert!(row.models[0].estimated_cost.is_none());
    assert_eq!(row.models[0].unpriced_tokens, 1040);
    assert_eq!(row.days.len(), 1);
    assert_eq!(row.days[0].tokens, 1040);
    assert_eq!(row.days[0].estimated_cost, None);
}

/// An account the core has read is a history even when the read found no spend: the row is a
/// scanned engine of nothing, which is a different state from an account never read at all.
#[tokio::test]
async fn an_account_that_was_read_and_reported_no_spend_is_a_scanned_engine_of_nothing() {
    let dir = crate::testing::TempDir::new();
    let center = UsageCenter::new(dir.path()).unwrap();
    center.set_skip_local_files(true);
    let settings = crate::store::default_settings();
    let store = crate::store::Store::open(&dir.path().join("orbyn.db"), "epoch-a").unwrap();
    let cursor_row = |report: &UsageReport| {
        report
            .engines
            .iter()
            .find(|row| row.engine == CURSOR)
            .cloned()
    };

    assert!(cursor_row(&center.report(Some(&store), &settings, None).await.unwrap()).is_none());

    // One whole day of the account's history was read and the account billed nothing on it.
    let day = 1_791_676_800_000;
    store
        .record_account_report(CURSOR, day, day + 86_400_000 - 1, &[], day)
        .unwrap();

    let report = center.report(Some(&store), &settings, None).await.unwrap();
    let row = cursor_row(&report).expect("an account that was read is reported");
    assert_eq!(row.status, "scanned");
    assert!(row.models.is_empty(), "no spend on it");
    assert!(row.days.is_empty(), "and no day holds any");
    // A read that came back with no spend is not "Not connected": the read window is kept, and
    // the zero is what the read covered. This selection is all-time, so the read is marked partial
    // rather than a complete total; a bounded fresh read of zero is tested below.
    assert_eq!(row.billed_cents, Some(0));
    let read = row
        .billed_read
        .as_ref()
        .expect("the read window is reported");
    assert!(
        !read.complete,
        "an all-time selection reaches before the read window"
    );
    assert!(
        row.coverage
            .iter()
            .any(|note| note.contains("Cursor account statement is partial"))
    );
}

fn seed_run_usage(
    store: &crate::store::Store,
    project_id: &str,
    engine: &str,
    ended_at: &str,
    model: &str,
    input_tokens: u64,
) {
    let thread = store
        .create_thread(crate::store::NewThread {
            project_id: project_id.to_owned(),
            title: engine.to_owned(),
            engine: engine.to_owned(),
            model: Some(model.to_owned()),
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let usage = orbyn_contracts::ThreadUsage {
        total_tokens: Some(input_tokens + 1),
        context_window: None,
        raw: json!({ "model": model, "input_tokens": input_tokens, "output_tokens": 1 }),
    };
    store.insert_completed_run_usage(&thread.id, engine, None, ended_at, &usage);
}

#[tokio::test]
async fn run_usage_merges_all_providers_without_double_counting() {
    let dir = crate::testing::TempDir::new();
    let center = UsageCenter::new(dir.path()).unwrap();
    center.set_skip_local_files(true);
    let settings = crate::store::default_settings();
    let store = crate::store::Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    let project = store
        .add_project(crate::store::NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();

    // Seed runs for opencode, grok, custom ACP, and cursor (without account_read).
    seed_run_usage(
        &store,
        &project.id,
        "grok",
        "2026-12-05T10:00:00Z",
        "grok-3",
        50,
    );
    seed_run_usage(
        &store,
        &project.id,
        "opencode",
        "2026-12-05T10:00:00Z",
        "gpt-5",
        60,
    );
    seed_run_usage(
        &store,
        &project.id,
        "zed-acp",
        "2026-12-05T10:00:00Z",
        "sonnet",
        70,
    );
    seed_run_usage(
        &store,
        &project.id,
        "cursor",
        "2026-12-05T10:00:00Z",
        "cur-1",
        80,
    );

    // Also seed a billed cursor event on a different day (2026-12-06) without account_read:
    // cursor should include both billed day 12-06 and run day 12-05.
    let events = crate::store::parse_billed_events(
        CURSOR,
        &json!({ "usageEventsDisplay": [{
            "timestamp": "1796515200000",
            "model": "claude-4.5",
            "conversationId": "c1",
            "tokenUsage": { "inputTokens": 100, "outputTokens": 5 },
        }]}),
    );
    store.record_billed_events(&events).unwrap();

    let report = center.report(Some(&store), &settings, None).await.unwrap();
    let names: Vec<&str> = report.engines.iter().map(|e| e.engine.as_str()).collect();
    // Order: first-class providers (claude, codex, muse, pi, opencode, cursor, grok) then custom ACP.
    let opencode_idx = names.iter().position(|&n| n == "opencode").unwrap();
    let cursor_idx = names.iter().position(|&n| n == "cursor").unwrap();
    let grok_idx = names.iter().position(|&n| n == "grok").unwrap();
    let custom_idx = names.iter().position(|&n| n == "zed-acp").unwrap();
    assert!(opencode_idx < cursor_idx && cursor_idx < grok_idx && grok_idx < custom_idx);

    let cursor = report
        .engines
        .iter()
        .find(|e| e.engine == "cursor")
        .unwrap();
    assert_eq!(cursor.days.len(), 2, "billed day + unbilled run day");

    // Once Cursor account_read is recorded, cursor runs.usage rows are not appended.
    let day_ms = 1_796_515_200_000u64;
    store
        .record_account_report(CURSOR, day_ms, day_ms + 86_400_000 - 1, &events, day_ms)
        .unwrap();
    let report_after_read = center.report(Some(&store), &settings, None).await.unwrap();
    let cursor_after = report_after_read
        .engines
        .iter()
        .find(|e| e.engine == "cursor")
        .unwrap();
    assert_eq!(cursor_after.days.len(), 1);
}

#[tokio::test]
async fn local_snapshot_fits_record_limit_and_contains_no_paths() {
    let dir = crate::testing::TempDir::new();
    let center = UsageCenter::new(dir.path()).unwrap();
    center.set_skip_local_files(true);
    let mut settings = crate::store::default_settings();
    settings.model_prices.push(ModelPrice {
        model: "grok-3".into(),
        input: 2.0,
        output: 10.0,
        cache_read: 0.0,
        cache_write: 0.0,
        tier: None,
        ..ModelPrice::default()
    });
    let store = crate::store::Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    let project = store
        .add_project(crate::store::NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();
    seed_run_usage(
        &store,
        &project.id,
        "grok",
        "2026-12-05T10:00:00Z",
        "grok-3",
        500_000,
    );

    let snap = center
        .local_snapshot(Some(&store), &settings)
        .await
        .unwrap();
    let stamp = crate::account::merge::Stamp {
        wall_ms: 1_760_000_000_000,
        counter: 0,
        device: "0123456789abcdef".to_owned(),
    };
    let record = crate::account::usage_record::to_record(&snap, stamp);
    assert!(crate::account::settings_record::record_bytes(&record) <= MAX_RECORD_BYTES);
    let parsed = crate::account::usage_record::from_record(&record).expect("snapshot round-trips");
    let grok = parsed.engines.iter().find(|e| e.engine == "grok").unwrap();
    assert_eq!(grok.entries[0].input, 500_000);
    assert!(grok.entries[0].estimated_cost.is_some());
    assert!(
        !serde_json::to_string(&parsed)
            .unwrap()
            .contains("history_path")
    );
}

#[tokio::test]
async fn report_for_device_merges_and_filters_peers_and_errors_on_unknown() {
    let dir = crate::testing::TempDir::new();
    let center = UsageCenter::new(dir.path()).unwrap();
    center.set_skip_local_files(true);
    let mut settings = crate::store::default_settings();
    settings.model_prices.push(ModelPrice {
        model: "m1".into(),
        input: 1_000_000.0,
        output: 0.0,
        cache_read: 0.0,
        cache_write: 0.0,
        tier: None,
        ..ModelPrice::default()
    });
    let store = crate::store::Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    let project = store
        .add_project(crate::store::NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();
    seed_run_usage(
        &store,
        &project.id,
        "opencode",
        "2026-12-05T10:00:00Z",
        "m1",
        10,
    );

    let peer = UsageDeviceSnapshot {
        device_id: "peer-linux".into(),
        device_name: "Linux Box".into(),
        os: "linux".into(),
        scanned_at: "2026-12-05T12:00:00Z".into(),
        engines: vec![
            SyncedEngineUsage {
                engine: "opencode".into(),
                status: "scanned".into(),
                entries: vec![SyncedUsageEntry {
                    day: "2026-12-05".into(),
                    model: "m1".into(),
                    tier: "standard".into(),
                    account: None,
                    input: 20,
                    output: 0,
                    cache_read: 0,
                    cache_write: 0,
                    unknown: 0,
                    estimated_cost: Some(20.0),
                    reported_cost: None,
                    reported_currency: None,
                }],
            },
            SyncedEngineUsage {
                engine: "fx".into(),
                status: "scanned".into(),
                entries: vec![SyncedUsageEntry {
                    day: "2026-12-05".into(),
                    model: "m1".into(),
                    tier: "standard".into(),
                    account: None,
                    input: 3,
                    output: 0,
                    cache_read: 0,
                    cache_write: 0,
                    unknown: 0,
                    estimated_cost: None,
                    reported_cost: None,
                    reported_currency: None,
                }],
            },
        ],
    };
    store
        .upsert_peer_usage_snapshot(
            &peer.device_id,
            &peer.device_name,
            &peer.os,
            &peer.scanned_at,
            &serde_json::to_string(&peer).unwrap(),
        )
        .unwrap();
    // Malformed peer payload is skipped cleanly.
    store
        .upsert_peer_usage_snapshot(
            "broken-peer",
            "Broken",
            "linux",
            "2026-12-05T00:00:00Z",
            "{bad json",
        )
        .unwrap();

    let all = center
        .report_for_device(Some(&store), &settings, None, None)
        .await
        .unwrap();
    assert_eq!(all.selected_device.as_deref(), Some("all"));
    assert_eq!(all.devices.len(), 2);
    assert!(all.devices[0].is_self);
    assert_eq!(all.devices[1].device_id, "peer-linux");
    let opencode = all.engines.iter().find(|e| e.engine == "opencode").unwrap();
    assert_eq!(opencode.models[0].input_tokens, 30);

    let local_only = center
        .report_for_device(Some(&store), &settings, None, Some("local"))
        .await
        .unwrap();
    assert_eq!(
        local_only.selected_device.as_deref(),
        Some(sanitize_device_id(center.host_id()).as_str())
    );
    assert_eq!(
        local_only
            .engines
            .iter()
            .find(|e| e.engine == "opencode")
            .unwrap()
            .models[0]
            .input_tokens,
        10
    );
    assert!(local_only.engines.iter().all(|e| e.engine != "fx"));

    let peer_only = center
        .report_for_device(Some(&store), &settings, None, Some("peer-linux"))
        .await
        .unwrap();
    assert_eq!(peer_only.selected_device.as_deref(), Some("peer-linux"));
    assert_eq!(
        peer_only
            .engines
            .iter()
            .find(|e| e.engine == "fx")
            .unwrap()
            .models[0]
            .input_tokens,
        3
    );

    let err = center
        .report_for_device(Some(&store), &settings, None, Some("nonexistent"))
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::NotFound(_)));
}
