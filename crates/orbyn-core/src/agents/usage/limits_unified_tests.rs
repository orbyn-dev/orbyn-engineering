//! Unified 6-provider limits, `keepLastGoodReadings`, and `credential_fingerprint` tests.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use orbyn_contracts::{EngineLimits, LimitWindow};
use serde_json::{Value, json};

use super::fingerprint::{has_shared_fingerprint_data, resolve_engine_fingerprint};
use super::limits::{limit_windows, pool_windows};
use crate::agents::driver::host::cursor;
use crate::agents::driver::{EngineDescriptor, EngineDriver, EngineProbe, RunHandle, RunSpec};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::testing::TempDir;

struct MockMeteredDriver {
    id: &'static str,
    family: &'static str,
    failed: AtomicBool,
    absent: AtomicBool,
    report: Mutex<Option<Value>>,
}

impl MockMeteredDriver {
    fn new(id: &'static str, family: &'static str, report: Value) -> Arc<Self> {
        Arc::new(Self {
            id,
            family,
            failed: AtomicBool::new(false),
            absent: AtomicBool::new(false),
            report: Mutex::new(Some(report)),
        })
    }
}

#[async_trait::async_trait]
impl EngineDriver for MockMeteredDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: self.id.into(),
            name: self.id.into(),
            tier: orbyn_contracts::EngineTier::Native,
            capabilities: serde_json::from_value(json!({
                "streaming": false, "approvals": false, "resume": false, "mcp": false,
                "sandbox": false, "managed": false, "skill_delivery": [], "goal_control": false,
                "decline_feedback": false, "permission_modes": []
            }))
            .unwrap(),
        }
    }

    fn family(&self) -> String {
        self.family.into()
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: Some("fake-provider".into()),
            ..EngineProbe::default()
        }
    }

    async fn start_run(
        &self,
        _: RunSpec,
        _: tokio::sync::mpsc::Sender<crate::agents::driver::EngineEvent>,
    ) -> Result<RunHandle> {
        Err(CoreError::Unsupported("fixture".into()))
    }

    async fn limits(&self) -> Result<Option<Value>> {
        if self.failed.load(Ordering::SeqCst) {
            return Err(CoreError::EngineUnavailable("transient failure".into()));
        }
        if self.absent.load(Ordering::SeqCst) {
            return Ok(None);
        }
        Ok(self.report.lock().unwrap().clone())
    }
}

fn test_core(dir: &TempDir) -> Core {
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    config.engines.claude_program = dir.path().join("no-claude").to_string_lossy().into_owned();
    config.engines.codex_program = dir.path().join("no-codex").to_string_lossy().into_owned();
    Core::open(config).unwrap()
}

#[tokio::test]
async fn unified_six_provider_limits_overview_normalizes_all_families() {
    let dir = TempDir::new();
    let core = test_core(&dir);

    let claude_report = json!({
        "planType": "max",
        "zero_spend_cap": true,
        "windows": [
            { "id": "five_hour", "label": "Session", "used_percent": 32.0, "window_minutes": 300, "resets_at": null, "kind": "session" },
            { "id": "seven_day", "label": "Weekly", "used_percent": 48.0, "window_minutes": 10080, "resets_at": null, "kind": "weekly" }
        ]
    });
    let codex_report = json!({
        "planType": "plus",
        "rateLimits": {
            "primary": { "usedPercent": 20.0, "windowDurationMins": 300 },
            "secondary": { "usedPercent": 60.0, "windowDurationMins": 10080 },
            "individualLimit": { "remainingPercent": 75.0 }
        }
    });
    let agy_report = serde_json::to_value(
        super::antigravity::limits::parse_usage_output(
            "antigravity",
            r#"{
                "status": "SUCCESS",
                "command": {
                    "name": "usage",
                    "data": { "groups": [{ "name": "Gemini Models", "buckets": [
                        { "id": "gemini-5h", "window": "5h", "remaining_fraction": 0.4 },
                        { "id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.8 },
                        { "id": "gemini-custom", "name": "Burst", "remaining_fraction": 0.5 }
                    ]}]}
                }
            }"#,
        )
        .unwrap(),
    )
    .unwrap();
    let cursor_report = cursor::parse_limits_reply(&json!({
        "billedCents": 420,
        "credentialFingerprint": "cursor-secret-id",
        "windows": [
            { "id": "totalPercentUsed", "label": "Overall", "usedPercent": 55.0, "windowDurationMins": 43200 }
        ]
    }))
    .unwrap()
    .unwrap();
    let opencode_report = json!({
        "planType": "go",
        "windows": [
            { "id": "go_rolling", "label": "Go session", "used_percent": 42.5, "window_minutes": 300, "resets_at": null, "kind": "session" }
        ]
    });
    let muse_report = json!({
        "planType": "tier-1",
        "windows": [
            { "id": "session", "label": "Session", "used_percent": 10.0, "window_minutes": 300, "resets_at": null, "kind": "session" }
        ]
    });

    for driver in [
        MockMeteredDriver::new("claude-inst", "claude", claude_report),
        MockMeteredDriver::new("codex-inst", "codex", codex_report),
        MockMeteredDriver::new("antigravity-inst", "antigravity", agy_report),
        MockMeteredDriver::new("cursor-inst", "cursor", cursor_report),
        MockMeteredDriver::new("opencode-inst", "opencode", opencode_report),
        MockMeteredDriver::new("muse-inst", "muse", muse_report),
    ] {
        core.engines.register(driver);
    }

    let overview = core.limits_overview(false).await.unwrap();
    assert!(
        overview.unavailable.is_empty(),
        "{:?}",
        overview.unavailable
    );
    assert_eq!(overview.engines.len(), 6);

    let find = |id: &str| {
        overview
            .engines
            .iter()
            .find(|engine| engine.engine == id)
            .unwrap_or_else(|| panic!("missing {id}"))
    };

    assert_eq!(find("claude-inst").zero_spend_cap, Some(true));
    assert_eq!(
        find("claude-inst").windows[0].kind.as_deref(),
        Some("session")
    );
    assert_eq!(
        find("codex-inst").windows[0].kind.as_deref(),
        Some("session")
    );
    assert_eq!(
        find("codex-inst").windows[1].kind.as_deref(),
        Some("weekly")
    );
    assert_eq!(
        find("codex-inst").windows[2].kind.as_deref(),
        Some("monthly")
    );
    assert_eq!(
        find("antigravity-inst").windows[0].kind.as_deref(),
        Some("session")
    );
    assert_eq!(
        find("antigravity-inst").windows[1].kind.as_deref(),
        Some("weekly")
    );
    assert_eq!(
        find("antigravity-inst").windows[2].kind.as_deref(),
        Some("other")
    );
    assert_eq!(
        find("cursor-inst").windows[0].kind.as_deref(),
        Some("monthly")
    );
    assert_eq!(find("cursor-inst").billed_cents, Some(420));
    assert!(
        find("cursor-inst")
            .credential_fingerprint
            .as_deref()
            .is_some_and(|fp| fp.starts_with("cursor:fp:") && !fp.contains("cursor-secret-id"))
    );
    assert_eq!(find("opencode-inst").plan.as_deref(), Some("go"));
    assert_eq!(
        find("opencode-inst").windows[0].kind.as_deref(),
        Some("session")
    );
    assert_eq!(find("muse-inst").plan.as_deref(), Some("tier-1"));
    assert_eq!(
        find("muse-inst").windows[0].kind.as_deref(),
        Some("session")
    );

    let session_pool = overview
        .pooled
        .iter()
        .find(|w| w.window_minutes == Some(300))
        .unwrap();
    assert_eq!(session_pool.used_percent, 60.0);
    assert_eq!(session_pool.account_count, Some(5));
}

#[tokio::test]
async fn keep_last_good_readings_retains_only_matching_fingerprint_and_evicts_properly() {
    let dir = TempDir::new();
    let core = test_core(&dir);
    let auth_path = dir
        .path()
        .join("data")
        .join("codex-homes")
        .join("codex-work")
        .join("auth.json");
    std::fs::create_dir_all(auth_path.parent().unwrap()).unwrap();
    std::fs::write(&auth_path, r#"{"token":"SECRET-CODEX-A"}"#).unwrap();

    let driver = MockMeteredDriver::new(
        "codex-work",
        "codex",
        json!({ "rateLimits": { "primary": { "usedPercent": 44.0, "windowDurationMins": 300 } } }),
    );
    core.engines.register(driver.clone());

    let first = core.engine_limits("codex-work", false).await.unwrap();
    assert_eq!(first.retained_last_good, None);
    let fp_a = first.credential_fingerprint.clone().unwrap();
    assert!(fp_a.starts_with("codex:fp:"));
    assert!(!fp_a.contains("SECRET-CODEX-A"));

    // Transient failure with !force and matching fingerprint retains last good reading.
    driver.failed.store(true, Ordering::SeqCst);
    let retained = core.engine_limits("codex-work", false).await.unwrap();
    assert_eq!(retained.retained_last_good, Some(true));
    assert_eq!(retained.windows[0].used_percent, 44.0);
    assert_eq!(
        retained.credential_fingerprint.as_deref(),
        Some(fp_a.as_str())
    );

    // Forced read skips retention, fails, and evicts retained entry.
    assert!(core.engine_limits("codex-work", true).await.is_err());
    assert!(core.engine_limits("codex-work", false).await.is_err());

    // Re-prime, then switch credentials -> evicts retained reading.
    driver.failed.store(false, Ordering::SeqCst);
    assert!(core.engine_limits("codex-work", false).await.is_ok());
    std::fs::write(&auth_path, r#"{"token":"SECRET-CODEX-B"}"#).unwrap();
    driver.failed.store(true, Ordering::SeqCst);
    assert!(core.engine_limits("codex-work", false).await.is_err());

    // Re-prime, then forget() (as after reset-credit redemption) -> evicts retained reading.
    driver.failed.store(false, Ordering::SeqCst);
    assert!(core.engine_limits("codex-work", false).await.is_ok());
    core.usage.forget();
    driver.failed.store(true, Ordering::SeqCst);
    assert!(core.engine_limits("codex-work", false).await.is_err());

    // Re-prime, then Unsupported -> evicts retained reading.
    driver.failed.store(false, Ordering::SeqCst);
    assert!(core.engine_limits("codex-work", false).await.is_ok());
    driver.absent.store(true, Ordering::SeqCst);
    assert!(matches!(
        core.engine_limits("codex-work", false).await,
        Err(CoreError::Unsupported(_))
    ));
    driver.absent.store(false, Ordering::SeqCst);
    driver.failed.store(true, Ordering::SeqCst);
    assert!(core.engine_limits("codex-work", false).await.is_err());
}

#[test]
fn credential_fingerprinting_never_leaks_secrets_and_pool_deduplicates_accounts() {
    let dir = TempDir::new();
    let data = dir.path().join("data");

    let codex_a = data.join("codex-homes/a/auth.json");
    let codex_b = data.join("codex-homes/b/auth.json");
    let codex_c = data.join("codex-homes/c/auth.json");
    for path in [&codex_a, &codex_b, &codex_c] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    }
    std::fs::write(&codex_a, r#"{"token":"RAW-SECRET-1"}"#).unwrap();
    std::fs::write(&codex_b, "  {\"token\":\"RAW-SECRET-1\"} \n").unwrap();
    std::fs::write(&codex_c, r#"{"token":"RAW-SECRET-2"}"#).unwrap();

    let fp_a = resolve_engine_fingerprint("codex", "a", None, &data, None, None, None).unwrap();
    let fp_b = resolve_engine_fingerprint("codex", "b", None, &data, None, None, None).unwrap();
    let fp_c = resolve_engine_fingerprint("codex", "c", None, &data, None, None, None).unwrap();

    assert_eq!(fp_a, fp_b);
    assert_ne!(fp_a, fp_c);
    assert!(fp_a.starts_with("codex:fp:"));
    assert!(!fp_a.contains("RAW-SECRET-1"));
    assert!(!fp_c.contains("RAW-SECRET-2"));

    let claude_dir = dir.path().join("claude-inst");
    std::fs::create_dir_all(&claude_dir).unwrap();
    std::fs::write(
        claude_dir.join(".credentials.json"),
        r#"{"oauth":"CLAUDE-SECRET"}"#,
    )
    .unwrap();
    let fp_claude = resolve_engine_fingerprint(
        "claude",
        "claude-work",
        None,
        &data,
        None,
        None,
        Some(&claude_dir),
    )
    .unwrap();
    assert!(fp_claude.starts_with("claude:fp:"));
    assert!(!fp_claude.contains("CLAUDE-SECRET"));

    let cursor_auth = data.join("cursor-auth");
    let cursor_inst = cursor_auth.join("instances/cursor-work");
    std::fs::create_dir_all(&cursor_inst).unwrap();
    std::fs::write(
        cursor_inst.join("auth.json"),
        r#"{"apiKey":"CURSOR-SECRET"}"#,
    )
    .unwrap();
    let fp_cursor = resolve_engine_fingerprint(
        "cursor",
        "cursor-work",
        None,
        &data,
        None,
        Some(&cursor_auth),
        None,
    )
    .unwrap();
    assert!(fp_cursor.starts_with("cursor:fp:"));
    assert!(!fp_cursor.contains("CURSOR-SECRET"));

    let make = |engine: &str, checked_at: &str, used: f64, fp: Option<&str>| EngineLimits {
        engine: engine.into(),
        checked_at: checked_at.into(),
        windows: vec![LimitWindow {
            id: "primary".into(),
            label: "5 hours".into(),
            used_percent: used,
            window_minutes: Some(300),
            resets_at: None,
            kind: Some("session".into()),
            model_ids: None,
            provider_ids: None,
        }],
        plan: None,
        billed_cents: None,
        credential_fingerprint: fp.map(str::to_owned),
        zero_spend_cap: None,
        retained_last_good: None,
        limits: json!({}),
    };

    let engines = vec![
        make("a", "2026-12-01T10:00:00Z", 90.0, Some(&fp_a)),
        make("b", "2026-12-01T10:05:00Z", 35.0, Some(&fp_b)),
        make("c", "2026-12-01T10:02:00Z", 50.0, Some(&fp_c)),
    ];
    assert!(has_shared_fingerprint_data(&engines));
    assert!(!has_shared_fingerprint_data(&[
        engines[0].clone(),
        engines[2].clone()
    ]));

    let pooled = pool_windows(&engines);
    assert_eq!(pooled.len(), 1);
    assert_eq!(pooled[0].engines, vec!["a", "b", "c"]);
    assert_eq!(pooled[0].account_count, Some(2));
    // Freshest for fp_a/fp_b is `b` (35%), combined with `c` (50%) -> 50%.
    assert_eq!(pooled[0].used_percent, 50.0);

    // Unused helper check: limit_windows still works with normalized windows.
    assert_eq!(
        limit_windows(&json!({ "windows": engines[0].windows })).len(),
        1
    );
}
