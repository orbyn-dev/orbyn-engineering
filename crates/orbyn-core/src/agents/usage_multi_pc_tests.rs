use std::sync::Arc;

use orbyn_contracts::{EngineUsage, ModelPrice, ProviderInstance, ServerSettings, ThreadUsage};
use serde_json::json;

use crate::account::fake::FakeDeviceApi;
use crate::account::merge::Stamp;
use crate::account::settings_record::record_bytes;
use crate::account::sync::sync_usage_with_api;
use crate::account::usage_record::{
    MAX_RECORD_BYTES, RECORD_TYPE, ZONE, local_device_name, local_os, sanitize_device_id, to_record,
};
use crate::account::{DeviceApi, DeviceError};
use crate::agents::usage::{CURSOR, FIRST_CLASS_PROVIDERS, UsageCenter};
use crate::error::CoreError;
use crate::store::{NewProject, NewThread, Store, default_settings, parse_billed_events};
use crate::testing::TempDir;

const SECRET_PROMPT: &str = "SECRET-PROMPT-SHOULD-NOT-LEAVE-PC";

fn period_start(days: u32) -> String {
    let today = time::OffsetDateTime::now_utc().date();
    (today - time::Duration::days(i64::from(days.max(1)) - 1)).to_string()
}

fn ts_days_ago(days: u32) -> String {
    format!("{}T10:00:00Z", period_start(days))
}

fn epoch_ms_days_ago(days: u32) -> u64 {
    let date =
        time::OffsetDateTime::now_utc().date() - time::Duration::days(i64::from(days.max(1)) - 1);
    let secs = date.midnight().assume_utc().unix_timestamp() + 10 * 3600;
    u64::try_from(secs).unwrap() * 1000
}

fn open_pc(host_id: &str) -> (TempDir, UsageCenter, Store, String) {
    let dir = TempDir::new();
    std::fs::write(dir.path().join("host-id"), host_id).unwrap();
    let center = UsageCenter::new(dir.path()).unwrap();
    center.set_skip_local_files(true);
    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    let project = store
        .add_project(NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();
    (dir, center, store, project.id)
}

fn seed_run(
    store: &Store,
    project_id: &str,
    title: &str,
    engine: &str,
    ended_at: &str,
    model: &str,
    (input, output): (u64, u64),
) {
    let thread = store
        .create_thread(NewThread {
            project_id: project_id.to_owned(),
            title: title.to_owned(),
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
    let usage = ThreadUsage {
        total_tokens: Some(input + output),
        context_window: None,
        raw: json!({
            "model": model,
            "input_tokens": input,
            "output_tokens": output,
            "prompt": title,
        }),
    };
    store.insert_completed_run_usage(&thread.id, engine, None, ended_at, &usage);
}

fn priced_settings() -> ServerSettings {
    let mut settings = default_settings();
    for model in [
        "claude-sonnet",
        "gpt-5",
        "muse-1",
        "pi-1",
        "opencode-1",
        "cursor-1",
        "kiro-1",
        "fx-1",
        "acp-1",
        "antigravity-1",
        "grok-3",
        "acme-1",
    ] {
        settings.model_prices.push(ModelPrice {
            model: model.into(),
            input: 1_000.0,
            output: 2_000.0,
            cache_read: 500.0,
            cache_write: 1_000.0,
            tier: None,
        });
    }
    settings
}

fn engine_tokens(usage: &EngineUsage) -> u64 {
    usage.days.iter().map(|day| day.tokens).sum()
}

fn engine_cost(usage: &EngineUsage) -> f64 {
    usage.days.iter().filter_map(|day| day.estimated_cost).sum()
}

fn assert_approx(actual: f64, expected: f64, label: &str) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "{label}: expected {expected}, got {actual}"
    );
}

fn stamp_for(device: &str, wall_ms: i64) -> Stamp {
    Stamp {
        wall_ms,
        counter: 0,
        device: device.to_owned(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn three_pcs_merge_all_providers_filter_devices_and_preserve_privacy() {
    let settings = priced_settings();
    let api = Arc::new(FakeDeviceApi::new());

    // PC 1: MacBook Pro ("PC-MacBook-Pro" -> "pc-macbook-pro")
    let (_d1, pc1_center, pc1_store, p1) = open_pc("PC-MacBook-Pro");
    assert_eq!(sanitize_device_id(pc1_center.host_id()), "pc-macbook-pro");

    // Recent claude run carrying a sensitive prompt that must never reach the relay.
    seed_run(
        &pc1_store,
        &p1,
        SECRET_PROMPT,
        "claude",
        &ts_days_ago(1),
        "claude-sonnet",
        (10_000, 5_000),
    );
    // Older claude run (> 30 days ago) excluded by 30d/7d filters, kept in all-time.
    seed_run(
        &pc1_store,
        &p1,
        "old claude run",
        "claude",
        &ts_days_ago(35),
        "claude-sonnet",
        (99_000, 1_000),
    );

    // Codex cumulative session dedup: Turn 2 supersedes Turn 1 in the same session.
    let codex_thread = pc1_store
        .create_thread(NewThread {
            project_id: p1.clone(),
            title: SECRET_PROMPT.into(),
            engine: "codex".into(),
            model: Some("gpt-5".into()),
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    pc1_store.insert_completed_run_usage(
        &codex_thread.id,
        "codex",
        Some("codex-sess-1"),
        &ts_days_ago(1),
        &ThreadUsage {
            total_tokens: Some(6_000),
            context_window: None,
            raw: json!({
                "model": "gpt-5",
                "total": { "inputTokens": 5_000, "cachedInputTokens": 0, "outputTokens": 1_000 }
            }),
        },
    );
    pc1_store.insert_completed_run_usage(
        &codex_thread.id,
        "codex",
        Some("codex-sess-1"),
        &ts_days_ago(1),
        &ThreadUsage {
            total_tokens: Some(25_000),
            context_window: None,
            raw: json!({
                "model": "gpt-5",
                "total": { "inputTokens": 20_000, "cachedInputTokens": 0, "outputTokens": 5_000 }
            }),
        },
    );

    // Cursor billed event on day 2 + duplicate-day run on day 2 (must not double-count) + day 1 run.
    let cursor_events = parse_billed_events(
        CURSOR,
        &json!({ "usageEventsDisplay": [{
            "timestamp": epoch_ms_days_ago(2).to_string(),
            "model": "cursor-1",
            "conversationId": "c1",
            "tokenUsage": { "inputTokens": 30_000, "outputTokens": 5_000 },
        }]}),
    );
    pc1_store.record_billed_events(&cursor_events).unwrap();
    seed_run(
        &pc1_store,
        &p1,
        "same-day cursor run",
        "cursor",
        &ts_days_ago(2),
        "cursor-1",
        (88_000, 1_000),
    );
    seed_run(
        &pc1_store,
        &p1,
        "day-1 cursor run",
        "cursor",
        &ts_days_ago(1),
        "cursor-1",
        (10_000, 2_000),
    );

    seed_run(
        &pc1_store,
        &p1,
        "pi run",
        "pi",
        &ts_days_ago(1),
        "pi-1",
        (4_000, 1_000),
    );
    seed_run(
        &pc1_store,
        &p1,
        "kiro run",
        "kiro",
        &ts_days_ago(1),
        "kiro-1",
        (6_000, 2_000),
    );

    // PC 2: Windows Workstation ("pc-workstation")
    let (_d2, pc2_center, pc2_store, p2) = open_pc("pc-workstation");
    let instances = vec![ProviderInstance {
        id: "local-acp-inst".into(),
        driver: "_local_acp".into(),
        name: Some("Local ACP".into()),
        accent: None,
        enabled: true,
        program: Some("my-acp".into()),
        args: vec![],
        auto_compact_window: None,
    }];
    pc2_store
        .set_setting(
            "pref:provider_instances",
            &serde_json::to_string(&instances).unwrap(),
        )
        .unwrap();
    seed_run(
        &pc2_store,
        &p2,
        "pc2 codex",
        "codex",
        &ts_days_ago(1),
        "gpt-5",
        (10_000, 3_000),
    );
    seed_run(
        &pc2_store,
        &p2,
        "pc2 opencode recent",
        "opencode",
        &ts_days_ago(1),
        "opencode-1",
        (8_000, 2_000),
    );
    // Older than 7 days (`period_start(14)`): included in 30d, excluded in 7d.
    seed_run(
        &pc2_store,
        &p2,
        "pc2 opencode 14d",
        "opencode",
        &ts_days_ago(14),
        "opencode-1",
        (5_000, 1_000),
    );
    seed_run(
        &pc2_store,
        &p2,
        "pc2 fx",
        "fx",
        &ts_days_ago(1),
        "fx-1",
        (12_000, 4_000),
    );
    seed_run(
        &pc2_store,
        &p2,
        "pc2 acp",
        "local-acp-inst",
        &ts_days_ago(1),
        "acp-1",
        (14_000, 3_000),
    );
    seed_run(
        &pc2_store,
        &p2,
        "pc2 custom acp",
        "acme-acp",
        &ts_days_ago(1),
        "acme-1",
        (9_000, 1_000),
    );
    let mut pc2_snap = pc2_center
        .local_snapshot(Some(&pc2_store), &settings)
        .await
        .unwrap();
    pc2_snap.device_name = "PC-Workstation".into();
    pc2_snap.os = "windows".into();

    // PC 3: Linux box ("pc-linux")
    let (_d3, pc3_center, pc3_store, p3) = open_pc("pc-linux");
    seed_run(
        &pc3_store,
        &p3,
        "pc3 claude",
        "claude",
        &ts_days_ago(1),
        "claude-sonnet",
        (15_000, 5_000),
    );
    seed_run(
        &pc3_store,
        &p3,
        "pc3 muse",
        "muse",
        &ts_days_ago(1),
        "muse-1",
        (7_000, 3_000),
    );
    seed_run(
        &pc3_store,
        &p3,
        "pc3 antigravity",
        "antigravity",
        &ts_days_ago(1),
        "antigravity-1",
        (11_000, 2_000),
    );
    seed_run(
        &pc3_store,
        &p3,
        "pc3 grok",
        "grok",
        &ts_days_ago(1),
        "grok-3",
        (18_000, 6_000),
    );
    let mut pc3_snap = pc3_center
        .local_snapshot(Some(&pc3_store), &settings)
        .await
        .unwrap();
    pc3_snap.device_name = "PC-Linux".into();
    pc3_snap.os = "linux".into();

    // Publish PC 2 and PC 3 into shared FakeDeviceApi over `engineering.usage`.
    api.push_record(
        ZONE,
        RECORD_TYPE,
        &pc2_snap.device_id,
        &to_record(&pc2_snap, stamp_for("pc-workstation", 1_760_000_000_001)),
    )
    .await
    .unwrap();
    api.push_record(
        ZONE,
        RECORD_TYPE,
        &pc3_snap.device_id,
        &to_record(&pc3_snap, stamp_for("pc-linux", 1_760_000_000_002)),
    )
    .await
    .unwrap();

    // Sync PC 1 (pushes PC 1 snapshot, pulls PC 2 & PC 3, skips self).
    let pc1_snap = pc1_center
        .local_snapshot(Some(&pc1_store), &settings)
        .await
        .unwrap();
    let pulled = sync_usage_with_api(
        &pc1_store,
        api.as_ref(),
        Some(&pc1_snap),
        pc1_center.host_id(),
    )
    .await
    .unwrap();
    assert_eq!(pulled, 2);

    // Re-publish PC 2 and re-sync PC 1: idempotent overwrite, zero double-counting.
    api.push_record(
        ZONE,
        RECORD_TYPE,
        &pc2_snap.device_id,
        &to_record(&pc2_snap, stamp_for("pc-workstation", 1_760_000_000_003)),
    )
    .await
    .unwrap();
    let pulled_again = sync_usage_with_api(
        &pc1_store,
        api.as_ref(),
        Some(&pc1_snap),
        pc1_center.host_id(),
    )
    .await
    .unwrap();
    assert_eq!(pulled_again, 2);

    // 1. Combined 30-day report (`None` and `Some("all")`).
    for selector in [None, Some("all")] {
        let report = pc1_center
            .report_for_device(Some(&pc1_store), &settings, Some(30), selector)
            .await
            .unwrap();
        assert_eq!(report.selected_device.as_deref(), Some("all"));
        let names: Vec<&str> = report.engines.iter().map(|e| e.engine.as_str()).collect();
        let mut expected_order: Vec<&str> = FIRST_CLASS_PROVIDERS
            .iter()
            .copied()
            .filter(|id| *id != "gemini")
            .collect();
        expected_order.push("acme-acp");
        assert_eq!(names, expected_order);
        assert_eq!(names[0], "claude");

        let expected_by_engine: &[(&str, u64, f64)] = &[
            ("claude", 35_000, 45.0),
            ("codex", 38_000, 46.0),
            ("muse", 10_000, 13.0),
            ("pi", 5_000, 6.0),
            ("opencode", 16_000, 19.0),
            ("cursor", 47_000, 54.0),
            ("kiro", 8_000, 10.0),
            ("fx", 16_000, 20.0),
            ("acp", 17_000, 20.0),
            ("antigravity", 13_000, 15.0),
            ("grok", 24_000, 30.0),
            ("acme-acp", 10_000, 11.0),
        ];
        for &(name, want_tokens, want_cost) in expected_by_engine {
            let engine = report
                .engines
                .iter()
                .find(|e| e.engine == name)
                .unwrap_or_else(|| panic!("missing engine {name}"));
            assert_eq!(engine_tokens(engine), want_tokens, "{name} tokens");
            assert_approx(engine_cost(engine), want_cost, name);
        }
    }

    // 2. Local-only view (`Some("local")`): only PC 1's counts.
    let local_report = pc1_center
        .report_for_device(Some(&pc1_store), &settings, Some(30), Some("local"))
        .await
        .unwrap();
    assert_eq!(
        local_report.selected_device.as_deref(),
        Some("pc-macbook-pro")
    );
    let local_total_tokens: u64 = local_report.engines.iter().map(engine_tokens).sum();
    let local_total_cost: f64 = local_report.engines.iter().map(engine_cost).sum();
    assert_eq!(local_total_tokens, 100_000);
    assert_approx(local_total_cost, 120.0, "pc1 local cost");
    assert!(local_report.engines.iter().all(|e| !matches!(
        e.engine.as_str(),
        "opencode" | "fx" | "acp" | "acme-acp" | "antigravity" | "grok"
    )));

    // 3. Per-peer filters (`pc-workstation` and `pc-linux`), while `devices` lists all 3 PCs.
    let ws_report = pc1_center
        .report_for_device(
            Some(&pc1_store),
            &settings,
            Some(30),
            Some("pc-workstation"),
        )
        .await
        .unwrap();
    assert_eq!(ws_report.selected_device.as_deref(), Some("pc-workstation"));
    assert_eq!(
        ws_report
            .engines
            .iter()
            .filter(|e| e.status == "scanned")
            .map(|e| e.engine.as_str())
            .collect::<Vec<_>>(),
        vec!["codex", "opencode", "fx", "acp", "acme-acp"]
    );
    assert!(
        ws_report
            .engines
            .iter()
            .filter(|e| e.status != "scanned")
            .all(|e| e.status == "no_history" && engine_tokens(e) == 0)
    );
    assert_eq!(
        ws_report.engines.iter().map(engine_tokens).sum::<u64>(),
        72_000
    );
    assert_approx(
        ws_report.engines.iter().map(engine_cost).sum(),
        86.0,
        "pc2 cost",
    );

    // Check `devices` list invariants (`is_self` first, then alphabetical by device_name).
    assert_eq!(ws_report.devices.len(), 3);
    assert!(ws_report.devices[0].is_self);
    assert_eq!(ws_report.devices[0].device_id, "pc-macbook-pro");
    assert_eq!(ws_report.devices[0].device_name, local_device_name());
    assert_eq!(ws_report.devices[0].os, local_os());
    assert!(!ws_report.devices[0].scanned_at.is_empty());
    assert_eq!(ws_report.devices[0].total_tokens, 100_000);
    assert_approx(
        ws_report.devices[0].total_cost.unwrap(),
        120.0,
        "devices[0] cost",
    );
    assert_eq!(
        ws_report.devices[0].engines,
        vec!["claude", "codex", "pi", "cursor", "kiro"]
    );

    assert!(!ws_report.devices[1].is_self);
    assert_eq!(ws_report.devices[1].device_id, "pc-linux");
    assert_eq!(ws_report.devices[1].device_name, "PC-Linux");
    assert_eq!(ws_report.devices[1].os, "linux");
    assert_eq!(ws_report.devices[1].scanned_at, pc3_snap.scanned_at);
    assert_eq!(ws_report.devices[1].total_tokens, 67_000);
    assert_approx(
        ws_report.devices[1].total_cost.unwrap(),
        83.0,
        "devices[1] cost",
    );
    assert_eq!(
        ws_report.devices[1].engines,
        vec!["claude", "muse", "antigravity", "grok"]
    );

    assert!(!ws_report.devices[2].is_self);
    assert_eq!(ws_report.devices[2].device_id, "pc-workstation");
    assert_eq!(ws_report.devices[2].device_name, "PC-Workstation");
    assert_eq!(ws_report.devices[2].os, "windows");
    assert_eq!(ws_report.devices[2].scanned_at, pc2_snap.scanned_at);
    assert_eq!(ws_report.devices[2].total_tokens, 72_000);
    assert_approx(
        ws_report.devices[2].total_cost.unwrap(),
        86.0,
        "devices[2] cost",
    );
    assert_eq!(
        ws_report.devices[2].engines,
        vec!["codex", "opencode", "fx", "acp", "acme-acp"]
    );

    let linux_report = pc1_center
        .report_for_device(Some(&pc1_store), &settings, Some(30), Some("pc-linux"))
        .await
        .unwrap();
    assert_eq!(linux_report.selected_device.as_deref(), Some("pc-linux"));
    assert_eq!(linux_report.devices.len(), 3);
    assert_eq!(
        linux_report
            .engines
            .iter()
            .filter(|e| e.status == "scanned")
            .map(|e| e.engine.as_str())
            .collect::<Vec<_>>(),
        vec!["claude", "muse", "antigravity", "grok"]
    );
    assert!(
        linux_report
            .engines
            .iter()
            .filter(|e| e.status != "scanned")
            .all(|e| e.status == "no_history" && engine_tokens(e) == 0)
    );
    assert_eq!(
        linux_report.engines.iter().map(engine_tokens).sum::<u64>(),
        67_000
    );

    // 4. Unknown device selector returns CoreError::NotFound.
    let err = pc1_center
        .report_for_device(Some(&pc1_store), &settings, Some(30), Some("unknown-pc"))
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::NotFound(_)));

    // 5. `days: Some(7)` drops PC 2's 14-day-old opencode entry, while `days: None` keeps PC 1's 35-day-old claude entry.
    let week_report = pc1_center
        .report_for_device(Some(&pc1_store), &settings, Some(7), None)
        .await
        .unwrap();
    let opencode_7d = week_report
        .engines
        .iter()
        .find(|e| e.engine == "opencode")
        .unwrap();
    assert_eq!(engine_tokens(opencode_7d), 10_000);
    assert_approx(engine_cost(opencode_7d), 12.0, "opencode 7d cost");
    let ws_7d = week_report
        .devices
        .iter()
        .find(|d| d.device_id == "pc-workstation")
        .unwrap();
    assert_eq!(ws_7d.total_tokens, 66_000);
    assert_approx(ws_7d.total_cost.unwrap(), 79.0, "pc2 7d cost");

    let all_time = pc1_center
        .report_for_device(Some(&pc1_store), &settings, None, None)
        .await
        .unwrap();
    let claude_all_time = all_time
        .engines
        .iter()
        .find(|e| e.engine == "claude")
        .unwrap();
    assert_eq!(engine_tokens(claude_all_time), 135_000);

    // 6. Raw relayed records fit within MAX_RECORD_BYTES and never leak prompts or history paths.
    let raw_records = api.pull_records(ZONE).await.unwrap();
    assert_eq!(raw_records.len(), 3);
    for (record_id, record) in &raw_records {
        assert!(
            record_bytes(record) <= MAX_RECORD_BYTES,
            "record {record_id} exceeded {MAX_RECORD_BYTES} bytes"
        );
        let serialized = serde_json::to_string(
            &record
                .iter()
                .map(|(k, f)| (k.as_str(), &f.value))
                .collect::<std::collections::BTreeMap<_, _>>(),
        )
        .unwrap();
        assert!(
            !serialized.contains("SECRET-PROMPT"),
            "record {record_id} leaked secret prompt"
        );
        assert!(
            !serialized.contains("history_path"),
            "record {record_id} leaked history_path"
        );
    }

    // 7. DeviceError::Unauthorized on pull clears cached peer snapshots.
    assert_eq!(pc1_store.list_peer_usage_snapshots().unwrap().len(), 2);
    api.fail_every_call(Some(DeviceError::Unauthorized));
    let pull_err = sync_usage_with_api(&pc1_store, api.as_ref(), None, pc1_center.host_id())
        .await
        .unwrap_err();
    assert!(matches!(pull_err, CoreError::Account { .. }));
    assert!(pc1_store.list_peer_usage_snapshots().unwrap().is_empty());
}
