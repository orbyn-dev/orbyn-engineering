//! Phase 4 Cursor / Grok Build (`@cursor/sdk 1.5.5`) parity tests:
//! open options (`plan`/`agent`, `autoReview`, `full-access`, `stateDir`),
//! limits (`totalPercentUsed`/`autoPercentUsed`/`apiPercentUsed`/`billedCents`),
//! image attachments + `generated-image` delta projection, `rollback`, `stopTask`,
//! `one_shot`, `skills`, Option B browser `auth/*`, and `UsageReport` `billed_cents`.

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{AgUiEvent, CustomEngine, EngineTier, PermissionMode};
use serde_json::json;
use tokio::sync::mpsc;

use super::{Pool, fast};
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::host::cursor;
use crate::agents::driver::host::delta::DeltaMapper;
use crate::agents::driver::host::{HostDriver, HostSpec};
use crate::agents::driver::{EngineDriver, EngineEvent};
use crate::testing::TempDir;

const PARITY_HOST_JS: &str = r#"
import readline from "node:readline";
import fs from "node:fs";

const logPath = process.env.ORBYN_TEST_LOG;
const record = (obj) => { if (logPath) fs.appendFileSync(logPath, JSON.stringify(obj) + "\n"); };
const send = (obj) => process.stdout.write(JSON.stringify(obj) + "\n");

send({
  type: "hello",
  protocol: 1,
  host: "parity-test",
  family: "cursor",
  sdk: { name: "@cursor/sdk", version: "1.5.5" },
  capabilities: [
    "steer", "models", "usage", "limits", "rollback", "stopTask",
    "backgroundReport", "one_shot", "skills",
    "auth/login", "auth/status", "auth/logout", "auth/cancel"
  ],
});

let loggedIn = false;
let pendingLoginId = null;

const rl = readline.createInterface({ input: process.stdin });
rl.on("line", (line) => {
  if (!line.trim()) return;
  const req = JSON.parse(line);
  record(req);
  const ok = (result) => send({ type: "response", id: req.id, ok: true, result });
  switch (req.type) {
    case "init": return ok({});
    case "ping": return ok({});
    case "open": return ok({ engineSessionId: req.engineSessionId || "cur-sess-1" });
    case "closeSession": return ok(null);
    case "send": {
      ok({ runId: "turn-1", engineSessionId: "cur-sess-1", turnId: "turn-1" });
      send({
        type: "delta",
        sendId: req.id,
        update: {
          type: "generated-image",
          callId: "img-call-1",
          filePath: "/tmp/out.png",
          description: "A test diagram",
          imageData: "aGVsbG8=",
        },
      });
      send({
        type: "runDone",
        sendId: req.id,
        ok: true,
        result: { reason: "completed", threadDisposition: "reusable" },
      });
      return;
    }
    case "limits":
      return ok({
        checkedAt: "2026-12-15T12:00:00Z",
        windows: [
          { id: "totalPercentUsed", kind: "monthly", label: "Overall", usedPercent: 42.5, resetsAt: "2027-01-01T00:00:00Z", windowDurationMins: 43200 },
          { id: "autoPercentUsed", kind: "monthly", label: "Cursor Models", usedPercent: 20.0, resetsAt: "2027-01-01T00:00:00Z", windowDurationMins: 43200 },
          { id: "apiPercentUsed", kind: "monthly", label: "Other Models", usedPercent: 65.0, resetsAt: "2027-01-01T00:00:00Z", windowDurationMins: 43200 },
        ],
        billedCents: 1850,
        period: { startsAt: "2026-12-01T00:00:00Z", resetsAt: "2027-01-01T00:00:00Z" },
      });
    case "rollback":
      return ok({ ok: req.toTurn === "turn-1" });
    case "stopTask":
      return ok({ stopped: req.taskId === "bg-shell-1" });
    case "one_shot":
      return ok({ text: `echo:${req.prompt}:${req.model ?? "default"}`, status: "finished" });
    case "skills":
      return ok({ skills: [{ name: "review-pr", path: "/repo/.cursor/skills/review-pr/SKILL.md" }] });
    case "auth/status":
      if (pendingLoginId !== null) {
        return ok({
          status: "pending",
          source: "browser",
          loginUrl: "https://cursor.com/loginDeepControl?challenge=abc",
          instanceId: req.instanceId,
        });
      }
      return ok(loggedIn
        ? { status: "logged_in", source: "browser", email: "dev@example.com", instanceId: req.instanceId }
        : { status: "logged_out", source: "none", instanceId: req.instanceId });
    case "auth/login":
      pendingLoginId = req.id;
      send({
        type: "auth",
        requestId: req.id,
        event: "loginUrl",
        url: "https://cursor.com/loginDeepControl?challenge=abc",
        ...(req.instanceId ? { instanceId: req.instanceId } : {}),
      });
      return;
    case "auth/cancel":
      if (pendingLoginId !== null) {
        send({ type: "response", id: pendingLoginId, ok: false, error: { name: "AbortError", message: "cancelled", kind: "cancelled" } });
        pendingLoginId = null;
        return ok({ cancelled: true });
      }
      return ok({ cancelled: false });
    case "auth/logout":
      loggedIn = false;
      return ok({ status: "logged_out", cleared: true, instanceId: req.instanceId });
    default:
      return send({ type: "response", id: req.id, ok: false, error: { name: "Unsupported", message: `unknown ${req.type}`, kind: "unsupported" } });
  }
});
"#;

fn inner_cursor() -> Arc<dyn EngineDriver> {
    Arc::new(AcpDriver::new(CustomEngine {
        id: "cursor".into(),
        name: "Grok Build (Cursor)".into(),
        tier: EngineTier::Acp,
        target: std::env::current_exe()
            .expect("the test binary has a path")
            .to_string_lossy()
            .into_owned(),
        args: Vec::new(),
    }))
}

fn parity_pool(dir: &TempDir) -> Option<(Arc<Pool>, std::path::PathBuf)> {
    let node = super::node()?;
    let script = dir.path().join("cursor-parity-host.mjs");
    let log = dir.path().join("requests.jsonl");
    std::fs::write(&script, PARITY_HOST_JS).unwrap();
    let pool = Pool::new(
        "cursor",
        HostSpec {
            program: node,
            args: vec![script.into_os_string()],
            env: vec![("ORBYN_TEST_LOG".into(), log.to_string_lossy().into_owned())],
            instance: "cursor-parity-test".into(),
        },
        fast(),
        None,
    );
    Some((pool, log))
}

#[test]
fn cursor_open_options_support_plan_agent_auto_review_full_access_and_state_dir() {
    let dir = TempDir::new();
    let state_dir = cursor::ensure_state_dir(dir.path(), Some("work-1")).unwrap();
    assert!(state_dir.is_dir());
    assert!(cursor::validate_instance_id(Some("../escape")).is_err());

    let mut spec = crate::agents::driver::host::support::run_spec();
    spec.model = Some("composer-2.5".into());
    spec.mode = PermissionMode::FullAccess;
    spec.options
        .insert(crate::agents::selection::MODE.into(), "plan".into());
    let empty = crate::agents::driver::InstanceEnv::default();
    let full = cursor::open_options(&spec, Some("work-1"), Some(&state_dir), &empty);
    assert_eq!(full["mode"], "plan");
    assert_eq!(full["runtimeMode"], "full-access");
    assert_eq!(full["autoReview"], false);
    assert_eq!(full["local"]["sandboxOptions"]["enabled"], false);
    assert_eq!(full["expandWorkspaceMcp"], true);
    assert_eq!(full["instanceId"], "work-1");
    assert_eq!(full["stateDir"], json!(state_dir));

    spec.mode = PermissionMode::Supervised;
    spec.options.insert("autoReview".into(), "true".into());
    let supervised = cursor::open_options(&spec, None, None, &empty);
    assert_eq!(supervised["runtimeMode"], "supervised");
    assert_eq!(supervised["autoReview"], true);
    assert_eq!(supervised["expandWorkspaceMcp"], false);
    assert_eq!(
        supervised["local"]["sandboxOptions"]["enabled"],
        json!(!cfg!(windows))
    );
}

#[test]
fn cursor_delta_projects_generated_image_custom_event() {
    let mut mapper = DeltaMapper::for_family("cursor").unwrap();
    let events = mapper.map(&json!({
        "type": "generated-image",
        "callId": "call-img-1",
        "filePath": "/tmp/chart.png",
        "description": "Architecture diagram",
        "inlineDataOmitted": true,
    }));
    assert_eq!(events.len(), 1);
    match &events[0] {
        EngineEvent::Agui(AgUiEvent::Custom { name, value }) => {
            assert_eq!(name, "generated_image");
            assert_eq!(value["callId"], "call-img-1");
            assert_eq!(value["filePath"], "/tmp/chart.png");
            assert_eq!(value["description"], "Architecture diagram");
            assert_eq!(value["inlineDataOmitted"], true);
        }
        other => panic!("expected generated_image custom event, got {other:?}"),
    }
}

#[tokio::test]
async fn cursor_host_parity_rpcs_limits_rollback_stop_task_one_shot_skills_and_auth() {
    let dir = TempDir::new();
    let Some((pool, log)) = parity_pool(&dir) else {
        return;
    };
    let driver = HostDriver::new(inner_cursor(), pool.clone(), String::new());

    // Capabilities reflect Phase 4 parity.
    let caps = driver.descriptor().capabilities;
    assert!(caps.background_tasks);
    assert!(caps.stop_task);
    assert!(caps.revert);
    assert!(driver.supports_one_shot());

    // 1. Limits RPC parses totalPercentUsed / autoPercentUsed / apiPercentUsed + billedCents.
    let limits = driver.limits().await.unwrap().expect("limits value");
    let windows: Vec<orbyn_contracts::LimitWindow> =
        serde_json::from_value(limits["windows"].clone()).unwrap();
    assert_eq!(windows.len(), 3);
    assert_eq!(windows[0].id, "totalPercentUsed");
    assert_eq!(windows[0].used_percent, 42.5);
    assert_eq!(windows[1].id, "autoPercentUsed");
    assert_eq!(windows[2].id, "apiPercentUsed");
    assert_eq!(limits["billed_cents"], 1850);

    // 2. Image attachments flow through `send` and `generated-image` delta surfaces as an AG-UI event.
    let mut spec = crate::agents::driver::host::support::run_spec();
    spec.cwd = dir.path().to_path_buf();
    spec.attachments = vec![dir.path().join("screenshot.png")];
    let (tx, mut rx) = mpsc::channel(32);
    let handle = driver.start_run(spec, tx).await.unwrap();
    let mut saw_generated_image = false;
    while let Some(ev) = rx.recv().await {
        if let EngineEvent::Agui(AgUiEvent::Custom { name, value }) = ev
            && name == "generated_image"
        {
            assert_eq!(value["filePath"], "/tmp/out.png");
            saw_generated_image = true;
        }
    }
    let _ = handle.task.await;
    assert!(saw_generated_image, "generated-image delta must project");
    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(
        logged.contains("screenshot.png"),
        "image attachment path must be sent to cursor host: {logged}"
    );

    // 3. Rollback, stopTask, one_shot, skills.
    driver
        .revert_session(Path::new("/tmp"), "cur-sess-1", "turn-1")
        .await
        .unwrap();
    assert!(
        cursor::stop_task(&pool, "run-1", "bg-shell-1", true)
            .await
            .unwrap()
    );
    let answer = driver.one_shot("hi", Some("composer-2.5")).await.unwrap();
    assert_eq!(answer, "echo:hi:composer-2.5");
    let found_skills = cursor::skills(&pool, Some(dir.path())).await.unwrap();
    assert_eq!(found_skills.len(), 1);
    assert_eq!(found_skills[0]["name"], "review-pr");

    // 4. Option B per-instance browser auth: status -> login (receives loginUrl) -> cancel -> logout.
    let st = cursor::auth_status(&pool, Some("work-1"), None)
        .await
        .unwrap();
    assert_eq!(st.status, "logged_out");
    assert_eq!(st.instance_id.as_deref(), Some("work-1"));

    let started = cursor::auth_login(&pool, Some("work-1"), None, false)
        .await
        .unwrap();
    assert_eq!(started.status, "pending");
    assert_eq!(
        started.login_url.as_deref(),
        Some("https://cursor.com/loginDeepControl?challenge=abc")
    );
    let pending = cursor::auth_status(&pool, Some("work-1"), None)
        .await
        .unwrap();
    assert_eq!(pending.status, "pending");
    assert_eq!(
        pending.login_url.as_deref(),
        Some("https://cursor.com/loginDeepControl?challenge=abc")
    );
    assert!(
        cursor::auth_cancel(&pool, Some("work-1"), None)
            .await
            .unwrap()
    );
    let (out_status, cleared) = cursor::auth_logout(&pool, Some("work-1"), None)
        .await
        .unwrap();
    assert_eq!(out_status, "logged_out");
    assert!(cleared);
}

#[tokio::test]
async fn usage_report_surfaces_cursor_billed_cents() {
    let dir = TempDir::new();
    let center = crate::agents::usage::UsageCenter::new(dir.path()).unwrap();
    let settings = crate::store::default_settings();
    let store = crate::store::Store::open(&dir.path().join("orbyn.db"), "epoch-a").unwrap();
    let events = crate::store::parse_billed_events(
        "cursor",
        &json!({ "usageEventsDisplay": [{
            "timestamp": "1791676800000",
            "model": "claude-4.5",
            "tokenUsage": {
                "inputTokens": 100,
                "cacheReadTokens": 0,
                "cacheWriteTokens": 0,
                "outputTokens": 40,
                "totalCents": 275,
            },
        }]}),
    );
    store.record_billed_events(&events).unwrap();
    let report = center.report(Some(&store), &settings, None).await.unwrap();
    let row = report
        .engines
        .iter()
        .find(|row| row.engine == "cursor")
        .expect("cursor row");
    assert_eq!(row.billed_cents, Some(275));
}

#[test]
fn cursor_browser_auth_presence_and_oversized_generated_image_cap() {
    let dir = TempDir::new();
    let auth_dir = dir.path().join("cursor-auth");
    assert!(!cursor::has_saved_browser_auth(&auth_dir, None));

    let instance_dir = cursor::ensure_state_dir(dir.path(), None).unwrap();
    std::fs::write(
        instance_dir.join("auth.json"),
        json!({ "version": 1, "apiKey": "crsr_browser_1234", "apiKeyExpiresAtMs": u64::MAX })
            .to_string(),
    )
    .unwrap();
    assert!(cursor::has_saved_browser_auth(&auth_dir, None));

    std::fs::write(
        instance_dir.join("auth.json"),
        json!({ "version": 1, "apiKey": "crsr_expired_1234", "apiKeyExpiresAtMs": 1 }).to_string(),
    )
    .unwrap();
    assert!(!cursor::has_saved_browser_auth(&auth_dir, None));

    let mut mapper = DeltaMapper::for_family("cursor").unwrap();
    let events = mapper.map(&json!({
        "type": "generated-image",
        "callId": "call-huge",
        "imageData": "A".repeat(4 * 1024 * 1024 + 16),
    }));
    assert_eq!(events.len(), 1);
    match &events[0] {
        EngineEvent::Agui(AgUiEvent::Custom { name, value }) => {
            assert_eq!(name, "generated_image");
            assert!(value.get("imageData").is_none());
            assert_eq!(value["inlineDataOmitted"], true);
        }
        other => panic!("expected generated_image custom event, got {other:?}"),
    }
}
