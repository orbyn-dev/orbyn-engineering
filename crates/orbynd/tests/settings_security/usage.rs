//! Usage from local history and permission modes through the real service.

use crate::support;

use serde_json::{Value, json};
use support::{FAKE, Options, TempDir, setup, text_of};

#[tokio::test]
async fn claude_subscription_windows_use_control_ipc_without_a_prompt_or_account_data() {
    let dir = TempDir::new();
    let controls = dir.path().join("controls");
    let launches = dir.path().join("launches");
    let service = support::Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![
                ("ORBYN_FAKE_CLAUDE_USAGE".into(), "available".into()),
                (
                    "ORBYN_FAKE_CLAUDE_CONTROL_FILE".into(),
                    controls.to_string_lossy().into_owned(),
                ),
                (
                    "ORBYN_FAKE_LAUNCH_FILE".into(),
                    launches.to_string_lossy().into_owned(),
                ),
            ],
            ..Options::default()
        },
    );
    let response = service
        .get("/api/engines/claude/limits")
        .send()
        .await
        .unwrap();
    let code = response.status();
    let limits: Value = response.json().await.unwrap();
    assert_eq!(code, 200, "{limits}");
    assert_eq!(limits["plan"], "pro");
    assert_eq!(limits["windows"][0]["label"], "Session");
    assert_eq!(limits["windows"][0]["used_percent"], 54.0);
    assert_eq!(limits["windows"][0]["window_minutes"], 300);
    assert_eq!(limits["windows"][0]["resets_at"], "2027-01-15T08:00:00Z");
    assert_eq!(limits["windows"][1]["label"], "Weekly");
    assert!(limits["windows"][1]["resets_at"].is_null());
    assert_eq!(limits["windows"][2]["label"], "Weekly · Fable");
    assert_eq!(limits["windows"][3]["label"], "Monthly spend");
    assert_eq!(limits["windows"][3]["used_percent"], 25.0);
    assert!(!limits.to_string().contains("SECRET-MARKER"));
    assert!(!limits.to_string().contains("account"));
    assert!(!limits.to_string().contains("\"session\":"));
    assert!(limits["limits"].get("session").is_none());
    let frames = std::fs::read_to_string(&controls).unwrap();
    let frames: Vec<Value> = frames
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(frames.len(), 2);
    assert!(
        frames
            .iter()
            .all(|frame| frame["type"] == "control_request")
    );
    assert_eq!(frames[0]["request"], json!({ "subtype": "initialize" }));
    assert_eq!(frames[1]["request"], json!({ "subtype": "get_usage" }));
    let log = std::fs::read_to_string(&launches).unwrap();
    let probe: Value = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|entry| entry["mode"] == "claude-probe")
        .unwrap();
    let cwd = std::path::Path::new(probe["cwd"].as_str().unwrap());
    assert!(
        !cwd.exists(),
        "the probe is reaped and its isolated cwd removed"
    );
    assert_ne!(cwd, dir.path());
    let controls_count = || std::fs::read_to_string(&controls).unwrap().lines().count();
    let again = service.json("/api/engines/claude/limits").await;
    for field in ["plan", "windows", "limits"] {
        assert_eq!(again[field], limits[field]);
    }
    assert!(!again.to_string().contains("SECRET-MARKER"));
    assert_eq!(controls_count(), 4);
    let forced = service.json("/api/engines/claude/limits?force=true").await;
    assert!(!forced.to_string().contains("SECRET-MARKER"));
    assert_eq!(controls_count(), 6);
    // Unified overview probes Claude while keeping raw secret fields out.
    let overview = service.json("/api/limits").await;
    let claude = engine_of(&overview, "claude");
    assert_eq!(claude["plan"], "pro");
    assert_eq!(claude["windows"][0]["label"], "Session");
    assert_eq!(claude["windows"][0]["kind"], "session");
    assert!(!overview.to_string().contains("SECRET-MARKER"));
    assert!(!overview.to_string().contains("\"account\":"));
    assert!(!overview.to_string().contains("\"session\":"));
    assert_eq!(controls_count(), 8);
    service.stop().await;
}

#[tokio::test]
async fn claude_limits_stay_unknown_for_unavailable_errors_malformed_and_timed_out_replies() {
    for (mode, expected) in [
        ("error", 502),
        ("unavailable", 422),
        ("malformed", 502),
        ("silent", 502),
    ] {
        let dir = TempDir::new();
        let controls = dir.path().join("controls");
        let service = support::Service::start(
            &dir.path().join("data"),
            Options {
                env: vec![
                    ("ORBYN_FAKE_CLAUDE_USAGE".into(), mode.into()),
                    (
                        "ORBYN_FAKE_CLAUDE_CONTROL_FILE".into(),
                        controls.to_string_lossy().into_owned(),
                    ),
                ],
                ..Options::default()
            },
        );
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(8),
            service.get("/api/engines/claude/limits").send(),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(response.status(), expected, "{mode}");
        let body: Value = response.json().await.unwrap();
        assert!(
            !body.to_string().contains("SECRET-MARKER"),
            "{mode}: {body}"
        );
        assert!(body.get("windows").is_none(), "{mode}: {body}");
        if mode == "error" {
            let lines = || std::fs::read_to_string(&controls).unwrap().lines().count();
            let before = lines();
            let overview = service.json("/api/limits").await;
            let list = overview["unavailable"].as_array().unwrap();
            assert!(
                list.iter().any(|entry| entry["engine"] == "claude"),
                "{overview}"
            );
            assert!(!overview.to_string().contains("SECRET-MARKER"));
            assert_eq!(lines(), before + 2);
        }
        service.stop().await;
    }
}

fn write(path: std::path::PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[tokio::test]
async fn usage_comes_from_history_alone_and_never_from_credentials() {
    let dir = TempDir::new();
    let claude = dir.path().join("claude-home");
    let codex = dir.path().join("codex-home");
    write(
        claude.join("projects/p/s.jsonl"),
        r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"m","model":"opus","usage":{"input_tokens":10,"output_tokens":2}}}"#,
    );
    write(
        claude.join(".credentials.json"),
        r#"{"token":"SECRET-MARKER"}"#,
    );
    write(codex.join("auth.json"), r#"{"token":"SECRET-MARKER"}"#);
    let options = Options {
        env: vec![
            (
                "CLAUDE_CONFIG_DIR".into(),
                claude.to_string_lossy().into_owned(),
            ),
            ("CODEX_HOME".into(), codex.to_string_lossy().into_owned()),
            // A home that is not above `claude-home`, so the folder is named by its absolute path whatever TMPDIR is.
            (
                "HOME".into(),
                dir.path().join("person").to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    let report = service.json("/api/usage").await;
    assert!(!report.to_string().contains("SECRET-MARKER"));
    assert_eq!(
        report["host_id"],
        service.json("/api/usage").await["host_id"]
    );
    let engine = |name: &str| {
        report["engines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["engine"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(engine("codex")["status"], "no_history");
    // No local history means no folder to name; a folder outside home is shown as it is.
    assert!(engine("codex")["history_path"].is_null());
    let usage = engine("claude");
    assert_eq!(
        usage["history_path"],
        claude.join("projects").to_string_lossy().as_ref()
    );
    assert_eq!(usage["files_scanned"], 1);
    assert_eq!(usage["models"][0]["input_tokens"], 10);
    assert_eq!(usage["models"][0]["estimated_cost"], Value::Null);
    assert_eq!(usage["days"][0]["date"], "2026-10-30");

    // A new price shows on the next read, and a changed file is read again.
    let mut settings = service.json("/api/settings").await;
    settings["model_prices"] = json!([
        { "model": "opus", "input": 1000000.0, "output": 0.0, "cache_read": 0.0, "cache_write": 0.0 }
    ]);
    service
        .client
        .put(format!("{}/api/settings", service.url))
        .bearer_auth(&service.token)
        .json(&settings)
        .send()
        .await
        .unwrap();
    let priced = service.json("/api/usage").await;
    assert_eq!(priced["engines"][0]["models"][0]["estimated_cost"], 10.0);
}

/// Three Claude session logs scanned through the real service report exact file counts and settle.
#[tokio::test]
async fn the_scan_read_reports_files_done_against_the_total_and_settles() {
    let dir = TempDir::new();
    let claude = dir.path().join("claude-home");
    for name in ["a", "b", "c"] {
        write(
            claude.join(format!("projects/{name}/s.jsonl")),
            r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"m","model":"opus","usage":{"input_tokens":10,"output_tokens":2}}}"#,
        );
    }
    let options = Options {
        env: vec![(
            "CLAUDE_CONFIG_DIR".into(),
            claude.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    let of = |scan: &Value, name: &str| {
        scan["engines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["engine"] == name)
            .unwrap()
            .clone()
    };
    service.json("/api/usage").await;
    let scan = service.json("/api/usage/scan").await;
    assert_eq!(scan["running"], false);
    let claude = of(&scan, "claude");
    assert_eq!(
        (
            claude["files_done"].as_u64(),
            claude["files_total"].as_u64()
        ),
        (Some(3), Some(3))
    );
    let codex = of(&scan, "codex");
    assert_eq!(
        (codex["files_done"].as_u64(), codex["files_total"].as_u64()),
        (Some(0), Some(0))
    );
}

async fn history_service(dir: &TempDir) -> support::Service {
    let claude = dir.path().join("claude-home");
    write(
        claude.join("projects/p/s.jsonl"),
        &[
            r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"a","model":"opus","usage":{"input_tokens":1000000,"output_tokens":1000000,"cache_read_input_tokens":2000000,"speed":"standard","service_tier":"standard"}}}"#,
            r#"{"timestamp":"2026-10-31T01:00:00Z","message":{"id":"b","model":"opus","usage":{"input_tokens":1000000,"speed":"fast","service_tier":"standard"}}}"#,
            r#"{"timestamp":"2026-10-31T02:00:00Z","message":{"id":"c","model":"opus","usage":{"input_tokens":500000,"service_tier":"priority"}}}"#,
        ]
        .join("\n"),
    );
    let options = Options {
        env: vec![
            (
                "CLAUDE_CONFIG_DIR".into(),
                claude.to_string_lossy().into_owned(),
            ),
            (
                "CODEX_HOME".into(),
                dir.path().join("codex-home").to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    };
    setup(dir, options, "claude").await.0
}

pub(super) async fn put_prices(service: &support::Service, prices: Value) {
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

fn claude_of(report: &Value) -> Value {
    report["engines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["engine"] == "claude")
        .unwrap()
        .clone()
}

pub(super) fn engine_of(report: &Value, name: &str) -> Value {
    report["engines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["engine"] == name)
        .unwrap_or_else(|| panic!("no {name} row in {report}"))
        .clone()
}

/// A Muse `runtime.session` inference as its session log records it: microsecond
/// `recorded_at` and inclusive usage counters.
fn muse_inference(id: &str, inference: &str) -> String {
    format!(
        r#"{{"schema_version":1,"record_type":"event","payload_type":"runtime.session","payload_schema_version":1,"id":"{id}","recorded_at":1785578400123456,"stream":{{"kind":"session","id":"session-1"}},"payload":{{"source_run_record_id":"{inference}","event":{{"kind":"model_completed","model":"muse-wonder-full-1.0","usage":{{"input_tokens":100,"cache_read_tokens":60,"cache_write_tokens":10,"output_tokens":20,"reasoning_tokens":8}}}}}}}}"#
    )
}

#[tokio::test]
async fn muse_history_comes_from_its_session_logs_and_never_fabricates_spend() {
    let dir = TempDir::new();
    let data_home = dir.path().join("xdg-data");
    let session = data_home.join("muse/sessions/2026/08/01/session-1");
    write(
        session.join("session.jsonl"),
        &[
            muse_inference("envelope-1", "inference-1"),
            // The same inference copied into a log again must not double its spend.
            muse_inference("envelope-2", "inference-1"),
            "{not json".to_owned(),
            r#"{"schema_version":2,"record_type":"event","id":"x","recorded_at":1785578400123456}"#
                .to_owned(),
        ]
        .join("\n"),
    );
    write(
        session.join("telemetry.jsonl"),
        r#"{"input_tokens":999999}"#,
    );
    let options = Options {
        env: vec![(
            "XDG_DATA_HOME".into(),
            data_home.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let service = support::Service::start(&dir.path().join("data"), options);
    let muse = engine_of(&service.json("/api/usage").await, "muse");
    assert_eq!(muse["status"], "scanned", "{muse}");
    assert_eq!(
        muse["files_scanned"], 1,
        "only session.jsonl is a session log"
    );
    let model = &muse["models"][0];
    assert_eq!(model["model"], "muse-wonder-full-1.0");
    assert_eq!(model["input_tokens"], 30, "cached input is moved out");
    assert_eq!(model["cache_read_tokens"], 60);
    assert_eq!(model["cache_write_tokens"], 10);
    assert_eq!(model["output_tokens"], 20);
    assert_eq!(
        muse["days"][0],
        json!({ "date": "2026-08-01", "tokens": 120, "estimated_cost": null }),
        "a copied inference counts once and reasoning is already in output"
    );
    service.stop().await;

    // No Muse home is no history, never zero spend.
    let dir = TempDir::new();
    let empty = dir.path().join("empty");
    let service = support::Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![("XDG_DATA_HOME".into(), empty.to_string_lossy().into_owned())],
            ..Options::default()
        },
    );
    assert_eq!(
        engine_of(&service.json("/api/usage").await, "muse")["status"],
        "no_history"
    );
    service.stop().await;
}

#[tokio::test]
async fn cost_splits_by_token_type_and_tier_and_a_tier_never_borrows_the_standard_rate() {
    let dir = TempDir::new();
    let service = history_service(&dir).await;
    put_prices(
        &service,
        json!([
            { "model": "opus", "input": 1.0, "output": 10.0, "cache_read": 0.5, "cache_write": 0.0 },
            { "model": "opus", "input": 6.0, "output": 60.0, "cache_read": 3.0, "cache_write": 0.0, "tier": "fast" }
        ]),
    )
    .await;
    let model = claude_of(&service.json("/api/usage").await)["models"][0].clone();
    assert_eq!(model["model"], "opus");
    // Standard: 1 + 10 + 1; fast: 6. Priority has no rate of its own.
    assert_eq!(model["estimated_cost"], 18.0);
    assert_eq!(
        model["cost_split"],
        json!({ "input": 7.0, "output": 10.0, "cache_read": 1.0, "cache_write": 0.0 })
    );
    assert_eq!(model["unpriced_tokens"], 500_000);
    let tier = |name: &str| {
        model["tiers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tier| tier["tier"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(tier("standard")["tokens"], 4_000_000);
    assert_eq!(tier("fast")["estimated_cost"], 6.0);
    assert!(tier("priority")["estimated_cost"].is_null());
    assert_eq!(
        model["days"],
        json!([
            { "date": "2026-10-30", "tokens": 4_000_000, "estimated_cost": 12.0, "cost_currency": "USD" },
            { "date": "2026-10-31", "tokens": 1_500_000, "estimated_cost": 6.0, "cost_currency": "USD" }
        ])
    );
    let engine = claude_of(&service.json("/api/usage").await);
    assert_eq!(
        engine["days"], model["days"],
        "one model, so the engine's days match"
    );
    service.stop().await;
}

#[tokio::test]
async fn limits_come_from_the_engine_and_only_where_it_reports_them() {
    let dir = TempDir::new();
    let launches = dir.path().join("launches");
    let (service, _) = setup(
        &dir,
        Options {
            env: vec![(
                "ORBYN_FAKE_LAUNCH_FILE".into(),
                launches.to_string_lossy().into_owned(),
            )],
            ..Options::default()
        },
        "codex",
    )
    .await;
    let reads = || {
        std::fs::read_to_string(&launches)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|entry| entry["mode"] == "codex")
            .count()
    };
    let limits = service.json("/api/engines/codex/limits").await;
    assert_eq!(limits["limits"]["rateLimits"]["primary"]["usedPercent"], 12);
    assert!(
        !limits.to_string().contains("SECRET-MARKER"),
        "no account ID or upsell leaves the driver: {limits}"
    );
    let before = reads();
    let again = service.json("/api/engines/codex/limits").await;
    assert_eq!(again["limits"], limits["limits"]);
    assert_eq!(
        reads(),
        before + 1,
        "each explicit read asks a fresh fake app-server"
    );
    assert_eq!(limits["plan"], "plus");
    assert_eq!(limits["windows"][0]["label"], "5 hours");
    assert_eq!(limits["windows"][1]["label"], "7 days");
    assert_eq!(limits["windows"][0]["resets_at"], "2027-01-15T08:00:00Z");
    let forced = service.json("/api/engines/codex/limits?force=true").await;
    assert_eq!(forced["windows"], limits["windows"]);
    assert_eq!(reads(), before + 2);
    assert!(!forced.to_string().contains("SECRET-MARKER"));
    let overview = service.json("/api/limits").await;
    assert_eq!(overview["pooled"][0]["used_percent"], 12.0);
    assert_eq!(overview["pooled"][0]["engines"][0], "codex");
    let refreshed = service
        .post("/api/usage/refresh?days=7")
        .send()
        .await
        .unwrap();
    assert_eq!(refreshed.status(), 200);
    let claude = service
        .get("/api/engines/claude/limits")
        .send()
        .await
        .unwrap();
    assert_eq!(claude.status(), 422);
}

/// J14: Antigravity, OpenCode, Cursor and Grok have no allowed credential-free limits route yet.
/// Each one says so (422 `unsupported`) and none appears in the overview, so no figure is invented
/// and no token file or quota request is made on their behalf.
#[tokio::test]
async fn engines_without_an_allowed_limits_route_say_so_and_stay_out_of_the_overview() {
    let dir = TempDir::new();
    // Each engine is only offered when its CLI is on PATH, so a copy of the fake binary stands in
    // for each one. Without them the checks below could pass because nothing was discovered.
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let engines = [
        ("antigravity", "agy_acp_server"),
        ("opencode", "opencode"),
        ("cursor", "cursor-agent"),
        ("grok", "grok"),
    ];
    for (_, program) in engines {
        std::fs::copy(
            FAKE,
            bin.join(format!("{program}{}", std::env::consts::EXE_SUFFIX)),
        )
        .unwrap();
    }
    let mut search = vec![bin];
    search.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let service = support::Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![(
                "PATH".into(),
                std::env::join_paths(search)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            )],
            ..Options::default()
        },
    );
    let listed = service.json("/api/engines").await;
    for (engine, program) in engines {
        assert!(
            listed
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["id"] == engine),
            "{engine} ({program}) is discovered, so its absence from the overview means something: {listed}"
        );
    }
    for (engine, _) in engines {
        let response = service
            .get(&format!("/api/engines/{engine}/limits"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 422, "{engine}");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["code"], "unsupported", "{engine}: {body}");
        assert!(body.get("windows").is_none(), "{engine}: {body}");
    }
    let overview = service.json("/api/limits").await;
    for (engine, _) in engines {
        assert!(!overview.to_string().contains(engine), "{overview}");
    }
    service.stop().await;
}

#[tokio::test]
async fn a_turn_can_set_the_mode_and_full_access_never_widens_codex_writes() {
    let dir = TempDir::new();
    let file = dir.path().join("launches");
    let options = Options {
        env: vec![(
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            file.to_string_lossy().into_owned(),
        )],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "codex").await;
    let (code, _) = service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "[approve]", "permission_mode": "full_access" }),
        )
        .await;
    assert_eq!(code, 202);
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "decision accept"
    );
    let current = service.json(&format!("/api/threads/{thread}")).await;
    assert_eq!(current["lifecycle"]["permission_mode"], "full_access");
    let log = std::fs::read_to_string(&file).unwrap();
    let turn = log
        .lines()
        .find(|l| l.contains(r#""mode":"codex-turn""#))
        .unwrap();
    let entry: Value = serde_json::from_str(turn).unwrap();
    let params: Value = serde_json::from_str(entry["args"][0].as_str().unwrap()).unwrap();
    assert_eq!(params["approvalPolicy"], "never");
    assert_eq!(params["sandboxPolicy"]["type"], "workspaceWrite");
    assert_eq!(params["sandboxPolicy"]["networkAccess"], true);
    let root = dir.path().join("library").join("repo").join("project");
    assert_eq!(params["sandboxPolicy"]["writableRoots"], json!([root]));
}

#[tokio::test]
async fn claude_stays_on_the_gate_in_every_mode() {
    let dir = TempDir::new();
    let file = dir.path().join("launches");
    let target = dir.path().join("library/AGENTS.md");
    let options = Options {
        env: vec![
            (
                "ORBYN_FAKE_LAUNCH_FILE".into(),
                file.to_string_lossy().into_owned(),
            ),
            (
                "ORBYN_FAKE_WRITE_PATH".into(),
                target.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    };
    let (service, thread) = setup(&dir, options, "claude").await;
    service
        .patch(&thread, json!({ "permission_mode": "full_access" }))
        .await;
    service.admit(&thread, "[approve]").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let log = std::fs::read_to_string(&file).unwrap();
    assert!(log.contains(r#""--permission-mode","default""#));
    assert!(log.contains("--permission-prompt-tool"));
    assert!(!log.contains("bypassPermissions"));
    assert!(!log.contains("acceptEdits"));
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "permission allow"
    );
}

#[tokio::test]
async fn usage_route_supports_device_filter_and_peer_snapshots() {
    let dir = TempDir::new();
    let claude = dir.path().join("claude-home");
    let codex = dir.path().join("codex-home");
    let pi = dir.path().join("pi-home");
    let xdg_data = dir.path().join("xdg-data");
    let home = dir.path().join("home");
    write(
        claude.join("projects/p/s.jsonl"),
        r#"{"timestamp":"2026-12-05T01:00:00Z","message":{"id":"m-local","model":"opus","usage":{"input_tokens":10,"output_tokens":2}}}"#,
    );
    let options = Options {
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
            (
                "XDG_DATA_HOME".into(),
                xdg_data.to_string_lossy().into_owned(),
            ),
            ("HOME".into(), home.to_string_lossy().into_owned()),
        ],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;

    let res = service.get("/api/usage").send().await.unwrap();
    assert_eq!(res.status(), 200);
    let report: Value = res.json().await.unwrap();
    assert_eq!(report["selected_device"], "all", "{report}");
    let host_id = report["host_id"].as_str().unwrap().to_owned();
    let self_device_id = orbyn_core::account::usage_record::sanitize_device_id(&host_id);
    let devices = report["devices"].as_array().unwrap();
    assert!(!devices.is_empty(), "{report}");
    let self_entry = devices.iter().find(|row| row["is_self"] == true).unwrap();
    assert_eq!(self_entry["device_id"], self_device_id);

    let local_res = service.get("/api/usage?device=local").send().await.unwrap();
    assert_eq!(local_res.status(), 200);
    let local_report: Value = local_res.json().await.unwrap();
    assert_eq!(local_report["selected_device"], self_device_id);

    let missing_res = service
        .get("/api/usage?device=nonexistent-pc")
        .send()
        .await
        .unwrap();
    assert_eq!(missing_res.status(), 404);

    let peer_id = "peer-workstation";
    let peer_snapshot = orbyn_core::account::usage_record::UsageDeviceSnapshot {
        device_id: peer_id.into(),
        device_name: "Peer Workstation".into(),
        os: "linux".into(),
        scanned_at: "2026-12-06T12:00:00Z".into(),
        engines: vec![
            orbyn_core::account::usage_record::SyncedEngineUsage {
                engine: "kiro".into(),
                status: "scanned".into(),
                entries: vec![orbyn_core::account::usage_record::SyncedUsageEntry {
                    day: "2026-12-05".into(),
                    model: "kiro-sonnet".into(),
                    tier: "standard".into(),
                    account: None,
                    input: 120,
                    output: 30,
                    cache_read: 15,
                    cache_write: 5,
                    unknown: 0,
                    estimated_cost: None,
                    reported_cost: None,
                    reported_currency: None,
                }],
            },
            orbyn_core::account::usage_record::SyncedEngineUsage {
                engine: "grok".into(),
                status: "scanned".into(),
                entries: vec![orbyn_core::account::usage_record::SyncedUsageEntry {
                    day: "2026-12-05".into(),
                    model: "grok-4".into(),
                    tier: "standard".into(),
                    account: None,
                    input: 200,
                    output: 50,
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
    let store =
        orbyn_core::store::Store::open(&dir.path().join("data/orbyn.sqlite3"), "fixture").unwrap();
    store
        .upsert_peer_usage_snapshot(
            &peer_snapshot.device_id,
            &peer_snapshot.device_name,
            &peer_snapshot.os,
            &peer_snapshot.scanned_at,
            &serde_json::to_string(&peer_snapshot).unwrap(),
        )
        .unwrap();
    drop(store);

    let refresh_res = service
        .post("/api/usage/refresh?device=all")
        .send()
        .await
        .unwrap();
    assert_eq!(refresh_res.status(), 200);
    let all_report: Value = refresh_res.json().await.unwrap();
    assert_eq!(all_report["selected_device"], "all", "{all_report}");
    assert_eq!(all_report["devices"].as_array().unwrap().len(), 2);
    assert_eq!(
        engine_of(&all_report, "claude")["models"][0]["input_tokens"],
        10
    );
    let kiro_all = engine_of(&all_report, "kiro");
    assert_eq!(kiro_all["status"], "scanned");
    assert_eq!(kiro_all["models"][0]["model"], "kiro-sonnet");
    assert_eq!(kiro_all["models"][0]["input_tokens"], 120);
    assert_eq!(kiro_all["models"][0]["output_tokens"], 30);
    assert_eq!(kiro_all["models"][0]["cache_read_tokens"], 15);
    assert_eq!(kiro_all["models"][0]["cache_write_tokens"], 5);
    let grok_all = engine_of(&all_report, "grok");
    assert_eq!(grok_all["status"], "scanned");
    assert_eq!(grok_all["models"][0]["model"], "grok-4");
    assert_eq!(grok_all["models"][0]["input_tokens"], 200);
    assert_eq!(grok_all["models"][0]["output_tokens"], 50);

    let peer_res = service
        .get(&format!("/api/usage?device={peer_id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(peer_res.status(), 200);
    let peer_report: Value = peer_res.json().await.unwrap();
    assert_eq!(peer_report["selected_device"], peer_id);
    assert_eq!(peer_report["devices"].as_array().unwrap().len(), 2);
    let peer_engines: Vec<&str> = peer_report["engines"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["engine"].as_str())
        .collect();
    assert_eq!(peer_engines.len(), 2, "{peer_report}");
    assert!(peer_engines.contains(&"kiro"), "{peer_report}");
    assert!(peer_engines.contains(&"grok"), "{peer_report}");
    assert_eq!(
        engine_of(&peer_report, "kiro")["models"][0]["input_tokens"],
        120
    );
    assert_eq!(
        engine_of(&peer_report, "grok")["models"][0]["input_tokens"],
        200
    );

    service.stop().await;
}
