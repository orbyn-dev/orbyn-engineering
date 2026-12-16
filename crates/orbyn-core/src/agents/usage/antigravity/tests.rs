use std::path::Path;
use std::time::Duration;

use orbyn_contracts::{ModelAlias, ModelPrice};
use rusqlite::Connection;

use super::super::scan::{EngineProgress, ScanCache};
use super::super::summarize::summarize;
use super::super::{STANDARD_TIER, Tokens};
use super::limits_parse::parse_usage_output;
use super::{antigravity_rate_model, scan_antigravity_dirs};
use crate::app::{Core, CoreConfig};
use crate::error::CoreError;
use crate::testing::TempDir;

fn varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        out.push(byte | if value > 0 { 0x80 } else { 0 });
        if value == 0 {
            return out;
        }
    }
}

fn proto_num(field: u32, value: u64) -> Vec<u8> {
    let mut out = varint(u64::from(field) * 8);
    out.extend(varint(value));
    out
}

fn proto_bytes(field: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = varint(u64::from(field) * 8 + 2);
    out.extend(varint(payload.len() as u64));
    out.extend_from_slice(payload);
    out
}

fn proto_text(field: u32, text: &str) -> Vec<u8> {
    proto_bytes(field, text.as_bytes())
}

const SAMPLE_USAGE_JSON: &str = r#"{
  "status": "SUCCESS",
  "command": {
    "name": "usage",
    "data": {
      "groups": [
        {
          "name": "Claude and GPT models",
          "buckets": [
            {"id": "3p-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 0.6, "reset_time": "2026-12-08T06:54:52Z"},
            {"id": "3p-5h", "name": "Five Hour Limit Remaining", "window": "5h", "remaining_fraction": 1, "reset_time": "1970-01-01T00:00:00Z"}
          ]
        },
        {
          "name": "Gemini Models",
          "buckets": [
            {"id": "gemini-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 0.4327886402606964, "reset_time": "2026-12-08T06:54:52Z"},
            {"id": "gemini-5h", "name": "Five Hour Limit Remaining", "window": "5h", "remaining_fraction": 0, "reset_time": "2026-12-02T20:37:12Z"}
          ]
        }
      ]
    }
  }
}"#;

#[test]
fn parses_agy_usage_json_groups_and_omits_epoch_zero_reset() {
    let limits = parse_usage_output("antigravity", SAMPLE_USAGE_JSON).unwrap();
    assert_eq!(limits.engine, "antigravity");
    assert_eq!(limits.windows.len(), 4);
    assert_eq!(limits.windows[0].id, "gemini-5h");
    assert_eq!(limits.windows[0].label, "Session");
    assert_eq!(limits.windows[0].window_minutes, Some(300));
    assert_eq!(limits.windows[0].used_percent, 100.0);
    assert_eq!(
        limits.windows[0].resets_at.as_deref(),
        Some("2026-12-02T20:37:12Z")
    );

    assert_eq!(limits.windows[1].id, "gemini-weekly");
    assert_eq!(limits.windows[1].label, "Weekly");
    assert_eq!(limits.windows[1].window_minutes, Some(10_080));
    assert!((limits.windows[1].used_percent - 56.7211).abs() < 0.01);

    assert_eq!(limits.windows[2].id, "3p-5h");
    assert_eq!(limits.windows[2].label, "Claude and GPT session");
    assert_eq!(limits.windows[2].used_percent, 0.0);
    assert!(limits.windows[2].resets_at.is_none());

    assert_eq!(limits.windows[3].id, "3p-weekly");
    assert_eq!(limits.windows[3].label, "Claude and GPT weekly");
    assert!((limits.windows[3].used_percent - 40.0).abs() < 1e-6);
}

#[cfg(unix)]
fn write_fake_agy(dir: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let agy_dir = dir.join("tools").join("antigravity-acp");
    std::fs::create_dir_all(&agy_dir).unwrap();
    let script = agy_dir.join("agy");
    std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
fn antigravity_core(dir: &TempDir) -> Core {
    let data = dir.path().join("data");
    let mut config = CoreConfig::new(data, "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(vec!["antigravity".into()]);
    config.engines.claude_program = dir.path().join("no-claude").to_string_lossy().into_owned();
    config.engines.codex_program = dir.path().join("no-codex").to_string_lossy().into_owned();
    Core::open(config).unwrap()
}

#[cfg(unix)]
#[tokio::test]
async fn antigravity_limits_throttle_force_bypass_and_overview_managed_runtime() {
    let dir = TempDir::new();
    let core = antigravity_core(&dir);
    let data = dir.path().join("data");
    let count_file = dir.path().join("calls");
    let acp_dir = data
        .join("providers")
        .join("antigravity")
        .join(crate::util::sha256_hex(b"antigravity"))
        .join("antigravity-acp");
    std::fs::create_dir_all(&acp_dir).unwrap();
    std::fs::write(acp_dir.join("antigravity-oauth-token"), "tok-secret").unwrap();

    let body = format!(
        r#"if [ "$1" = "--version" ]; then echo "agy 1.5.22"; exit 0; fi
[ "$AGY_CLI_DISABLE_AUTO_UPDATE" = "true" ] || exit 11
[ -n "$SSH_CONNECTION" ] || exit 12
[ -z "$GEMINI_HOME" ] && [ -z "$GEMINI_API_KEY" ] || exit 13
[ -f "$HOME/.gemini/antigravity-cli/antigravity-oauth-token" ] || exit 14
echo x >> "{}"
printf '%s' '{}'"#,
        count_file.display(),
        SAMPLE_USAGE_JSON.replace('\n', " ")
    );
    write_fake_agy(&data, &body);

    let overview = core.limits_overview(false).await.unwrap();
    assert!(overview.engines.iter().any(|e| e.engine == "antigravity"));
    assert_eq!(
        std::fs::read_to_string(&count_file)
            .unwrap()
            .lines()
            .count(),
        1
    );

    // Within 5 minutes (`force == false`) hits throttle cache without spawning `agy`.
    let cached = core.engine_limits("antigravity", false).await.unwrap();
    assert_eq!(cached.windows.len(), 4);
    assert_eq!(
        std::fs::read_to_string(&count_file)
            .unwrap()
            .lines()
            .count(),
        1
    );

    // `force == true` bypasses throttle and re-probes.
    let forced = core.engine_limits("antigravity", true).await.unwrap();
    assert_eq!(forced.windows.len(), 4);
    assert_eq!(
        std::fs::read_to_string(&count_file)
            .unwrap()
            .lines()
            .count(),
        2
    );

    // Advancing past 5 minutes expires the throttle.
    core.usage
        .limits
        .antigravity
        .rewind_for_test("antigravity", Duration::from_secs(301));
    let after_window = core.engine_limits("antigravity", false).await.unwrap();
    assert_eq!(after_window.windows.len(), 4);
    assert_eq!(
        std::fs::read_to_string(&count_file)
            .unwrap()
            .lines()
            .count(),
        3
    );
}

#[cfg(unix)]
#[tokio::test]
async fn antigravity_limits_classifies_sign_in_and_old_cli() {
    let dir = TempDir::new();
    let core = antigravity_core(&dir);
    let data = dir.path().join("data");

    write_fake_agy(
        &data,
        "if [ \"$1\" = \"--version\" ]; then echo \"agy 1.5.22\"; exit 0; fi\necho 'Please sign in' >&2; exit 1",
    );
    let err = core.engine_limits("antigravity", true).await.unwrap_err();
    assert!(matches!(err, CoreError::Unsupported(ref msg) if msg.contains("Sign in")));

    write_fake_agy(
        &data,
        "if [ \"$1\" = \"--version\" ]; then echo \"agy 1.5.21\"; exit 0; fi\nexit 9",
    );
    let err = core.engine_limits("antigravity", true).await.unwrap_err();
    assert!(matches!(err, CoreError::Unsupported(ref msg) if msg.contains("1.5.22")));

    let acp_dir = data
        .join("providers")
        .join("antigravity")
        .join(crate::util::sha256_hex(b"antigravity"))
        .join("antigravity-acp");
    std::fs::create_dir_all(&acp_dir).unwrap();
    std::fs::write(acp_dir.join("antigravity-oauth-token"), "tok-secret").unwrap();
    write_fake_agy(
        &data,
        "if [ \"$1\" = \"--version\" ]; then exit 1; fi\necho 'Error: unexpected argument \"usage\"' >&2; exit 1",
    );
    let err = core.engine_limits("antigravity", true).await.unwrap_err();
    assert!(matches!(err, CoreError::Unsupported(ref msg) if msg.contains("1.5.22")));
}

#[cfg(unix)]
#[tokio::test]
async fn antigravity_limits_returns_sign_in_without_spawning_usage_when_token_absent() {
    let dir = TempDir::new();
    let core = antigravity_core(&dir);
    let data = dir.path().join("data");
    let usage_marker = dir.path().join("usage_spawned");
    let body = format!(
        r#"if [ "$1" = "--version" ]; then echo "agy 1.5.22"; exit 0; fi
touch "{}"
exit 99"#,
        usage_marker.display()
    );
    write_fake_agy(&data, &body);

    let err = core.engine_limits("antigravity", true).await.unwrap_err();
    assert!(matches!(
        err,
        CoreError::Unsupported(ref msg) if msg == "Sign in with Google to see Antigravity limits."
    ));
    assert!(
        !usage_marker.exists(),
        "agy usage must not be spawned when no token exists in the isolated profile"
    );
    assert!(super::limits::is_agy_cli(Path::new("/tmp/antigravity")));
    assert!(super::limits::is_agy_cli(Path::new("/tmp/agy")));
}

#[test]
fn antigravity_history_dedupes_protobuf_and_normalizes_gemini4_and_38_flash() {
    let dir = TempDir::new();
    let conv_dir = dir.path().join("conversations");
    std::fs::create_dir_all(&conv_dir).unwrap();

    // Index DB should be skipped even when present.
    let idx_conn = Connection::open(conv_dir.join("conversation_summaries.db")).unwrap();
    idx_conn
        .execute_batch("CREATE TABLE conversation_summaries (id TEXT);")
        .unwrap();
    std::fs::write(conv_dir.join("broken.db"), b"not sqlite").unwrap();

    let stamp = proto_num(1, 1_780_000_000);
    let shared_usage = [
        proto_num(2, 1_000_000),
        proto_num(3, 500_000),
        proto_num(4, 0),
        proto_num(5, 100_000),
        proto_num(9, 100_000),
        proto_text(11, "resp-shared"),
    ]
    .concat();
    let retry_usage = [
        proto_num(1, 1532), // gemini-4-neon
        proto_num(2, 500_000),
        proto_num(3, 250_000),
        proto_text(11, "resp-retry"),
    ]
    .concat();
    let gen_blob = proto_bytes(
        1,
        &[
            proto_bytes(4, &shared_usage),
            proto_text(19, "Gemini 3.8 Flash (High)"),
            proto_bytes(9, &proto_bytes(4, &stamp)),
        ]
        .concat(),
    );
    let step_blob = [
        proto_bytes(9, &shared_usage),
        proto_bytes(8, &stamp),
        proto_bytes(28, &proto_bytes(2, &retry_usage)),
    ]
    .concat();
    let step_38_id = [
        proto_bytes(
            9,
            &[
                proto_num(1, 1319),
                proto_num(2, 100_000),
                proto_num(3, 50_000),
            ]
            .concat(),
        ),
        proto_bytes(8, &stamp),
    ]
    .concat();
    let orch_blob = proto_bytes(
        1,
        &[
            proto_num(3, 1537), // gemini-pro-orchestrator-neon -> gemini-4-neon
            proto_bytes(4, &[proto_num(2, 500_000), proto_num(3, 250_000)].concat()),
            proto_bytes(9, &proto_bytes(4, &stamp)),
        ]
        .concat(),
    );

    let conn = Connection::open(conv_dir.join("session-1.db")).unwrap();
    conn.execute_batch("CREATE TABLE gen_metadata (idx INTEGER, data BLOB); CREATE TABLE steps (idx INTEGER, metadata BLOB);").unwrap();
    conn.execute(
        "INSERT INTO gen_metadata VALUES (?1, ?2)",
        rusqlite::params![0, gen_blob],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO steps VALUES (?1, ?2)",
        rusqlite::params![0, step_blob],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO steps VALUES (?1, ?2)",
        rusqlite::params![1, step_38_id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO gen_metadata VALUES (?1, ?2)",
        rusqlite::params![2, orch_blob],
    )
    .unwrap();

    // Second DB sharing `resp-shared` must deduplicate via union-find across DBs.
    let conn2 = Connection::open(conv_dir.join("session-2.db")).unwrap();
    conn2
        .execute_batch("CREATE TABLE steps (idx INTEGER, metadata BLOB);")
        .unwrap();
    conn2
        .execute(
            "INSERT INTO steps VALUES (?1, ?2)",
            rusqlite::params![
                0,
                [proto_bytes(9, &shared_usage), proto_bytes(8, &stamp)].concat()
            ],
        )
        .unwrap();

    let mut cache = ScanCache::default();
    let progress = EngineProgress::default();
    let outcome = scan_antigravity_dirs(&[conv_dir], &mut cache, None, &progress, &mut || {});
    let (status, scanned, skipped, totals) = (
        outcome.status,
        outcome.scanned,
        outcome.skipped,
        outcome.totals,
    );
    assert_eq!(status, "scanned");
    assert_eq!((scanned, skipped), (2, 1));

    let day = "2026-05-28";
    assert_eq!(
        totals.get(&(
            day.into(),
            "gemini-3.8-flash-high".into(),
            STANDARD_TIER.into()
        )),
        Some(&Tokens {
            input: 1_000_000,
            output: 500_000,
            cache_read: 100_000,
            cache_write: 0
        }),
        "shared key resp-shared counted once"
    );
    assert_eq!(
        totals.get(&(
            day.into(),
            "gemini-3.8-flash-medium".into(),
            STANDARD_TIER.into()
        )),
        Some(&Tokens {
            input: 100_000,
            output: 50_000,
            cache_read: 0,
            cache_write: 0
        })
    );
    assert_eq!(
        totals.get(&(day.into(), "gemini-4-neon".into(), STANDARD_TIER.into())),
        Some(&Tokens {
            input: 500_000,
            output: 250_000,
            cache_read: 0,
            cache_write: 0
        })
    );
    assert_eq!(
        totals.get(&(
            day.into(),
            "gemini-pro-orchestrator-neon".into(),
            STANDARD_TIER.into()
        )),
        Some(&Tokens {
            input: 500_000,
            output: 250_000,
            cache_read: 0,
            cache_write: 0
        })
    );

    // Built-in pricing prices all Gemini 4 + 3.8 Flash models out of the box.
    let defaults = crate::store::default_settings();
    let summary = summarize(
        "antigravity",
        (status.clone(), scanned, skipped, totals.clone(), None),
        &defaults,
        None,
    );
    let neon = summary
        .models
        .iter()
        .find(|m| m.model == "gemini-4-neon")
        .unwrap();
    assert!((neon.estimated_cost.unwrap() - 4.0).abs() < 1e-6); // 0.5*2 + 0.25*12 = 4.0
    let orch = summary
        .models
        .iter()
        .find(|m| m.model == "gemini-pro-orchestrator-neon")
        .unwrap();
    assert!((orch.estimated_cost.unwrap() - 4.0).abs() < 1e-6);
    let flash_high = summary
        .models
        .iter()
        .find(|m| m.model == "gemini-3.8-flash-high")
        .unwrap();
    assert!((flash_high.estimated_cost.unwrap() - (0.75 + 1.875 + 0.0075)).abs() < 1e-6);

    // User ServerSettings.model_prices and model_aliases override built-in pricing.
    let mut custom = crate::store::default_settings();
    custom.model_aliases.push(ModelAlias {
        model: "gemini-pro-orchestrator-neon".into(),
        counts_as: "gemini-4-neon".into(),
    });
    custom.model_prices.push(ModelPrice {
        model: "gemini-4-neon".into(),
        input: 10.0,
        output: 20.0,
        cache_read: 0.0,
        cache_write: 0.0,
        tier: None,
        ..ModelPrice::default()
    });
    let overridden = summarize(
        "antigravity",
        (status, scanned, skipped, totals, None),
        &custom,
        None,
    );
    let merged_neon = overridden
        .models
        .iter()
        .find(|m| m.model == "gemini-4-neon")
        .unwrap();
    assert!((merged_neon.estimated_cost.unwrap() - 20.0).abs() < 1e-6); // (0.5+0.5)*10 + (0.25+0.25)*20 = 20.0
    assert_eq!(antigravity_rate_model("gemini-4-neon-h"), "gemini-4-neon");
    assert_eq!(
        antigravity_rate_model("gemini-pro-orchestrator"),
        "gemini-4-carbon"
    );
    assert_eq!(
        antigravity_rate_model("gemini-4-hydrogen-orchestrator"),
        "gemini-4-hydrogen"
    );
    assert_eq!(
        antigravity_rate_model("gemini-pro-orchestrator-argon"),
        "gemini-4-argon"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn antigravity_limits_cache_invalidates_on_token_change_and_evicts_on_forced_error() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let mut config = CoreConfig::new(data.clone(), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    let core = Core::open(config).unwrap();
    let engine = orbyn_contracts::CustomEngine {
        id: "antigravity".into(),
        name: "Antigravity".into(),
        tier: orbyn_contracts::EngineTier::Acp,
        target: data
            .join("tools/antigravity-acp/agy")
            .to_string_lossy()
            .into_owned(),
        args: Vec::new(),
    };
    let known = crate::agents::engines::known::known_engine("antigravity").unwrap();
    core.engines.register(std::sync::Arc::new(
        crate::agents::driver::acp::AcpDriver::known(engine, known),
    ));
    let count_file = dir.path().join("calls");
    let fail_flag = dir.path().join("fail_usage");
    let acp_dir = data
        .join("providers")
        .join("antigravity")
        .join(crate::util::sha256_hex(b"antigravity"))
        .join("antigravity-acp");
    std::fs::create_dir_all(&acp_dir).unwrap();
    let token_path = acp_dir.join("antigravity-oauth-token");
    std::fs::write(&token_path, "tok-account-a").unwrap();

    let json_a = SAMPLE_USAGE_JSON.replace('\n', " ");
    let json_b = json_a.replace(
        "\"remaining_fraction\": 0,",
        "\"remaining_fraction\": 0.75,",
    );
    let body = format!(
        r#"if [ "$1" = "--version" ]; then echo "agy 1.5.22"; exit 0; fi
echo x >> "{count}"
if [ -f "{fail}" ]; then echo "transient error" >&2; exit 2; fi
tok=$(cat "$HOME/.gemini/antigravity-cli/antigravity-oauth-token")
if [ "$tok" = "tok-account-b" ]; then printf '%s' '{json_b}'; else printf '%s' '{json_a}'; fi"#,
        count = count_file.display(),
        fail = fail_flag.display(),
    );
    write_fake_agy(&data, &body);
    let calls = || {
        std::fs::read_to_string(&count_file)
            .unwrap()
            .lines()
            .count()
    };

    let first = core.engine_limits("antigravity", false).await.unwrap();
    assert_eq!(first.windows[0].used_percent, 100.0);
    let fp_a = first.credential_fingerprint.clone().unwrap();

    // Switching token on disk invalidates throttle cache even when !force.
    std::fs::write(&token_path, "tok-account-b").unwrap();
    let switched = core.engine_limits("antigravity", false).await.unwrap();
    assert!((switched.windows[0].used_percent - 25.0).abs() < 1e-6);
    assert_ne!(
        switched.credential_fingerprint.as_deref(),
        Some(fp_a.as_str())
    );
    assert_eq!(calls(), 2);

    // Forced probe failure evicts cached entry so subsequent !force does not resurrect stale limits.
    std::fs::write(&fail_flag, "1").unwrap();
    assert!(matches!(
        core.engine_limits("antigravity", true).await,
        Err(CoreError::EngineUnavailable(_))
    ));
    assert!(matches!(
        core.engine_limits("antigravity", false).await,
        Err(CoreError::EngineUnavailable(_))
    ));
    assert_eq!(calls(), 4);

    // Removing token on disk invalidates cache even when !force.
    std::fs::remove_file(&fail_flag).unwrap();
    assert!(core.engine_limits("antigravity", false).await.is_ok());
    std::fs::remove_file(&token_path).unwrap();
    assert!(matches!(
        core.engine_limits("antigravity", false).await,
        Err(CoreError::Unsupported(_))
    ));
}
