//! Phase 5D Pi (`t3code` parity) host tests:
//! `one_shot` / `write_text`, interactive `permission` & `question` frames with `respond`,
//! and `runtimeMode` / `serviceTier` forwarding in `open.options` & `send.options`.

use std::collections::BTreeMap;
use std::sync::Arc;

use orbyn_contracts::{AgUiEvent, PermissionMode};
use serde_json::Value;

use super::{Pool, fast, start};
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::host::{HostDriver, HostSpec};
use crate::agents::driver::{EngineDriver, EngineEvent, EngineOutcome};
use crate::governance::approvals::Verdict;
use crate::testing::TempDir;

const PI_PARITY_HOST_JS: &str = r#"
import readline from "node:readline";
import fs from "node:fs";

const logPath = process.env.ORBYN_TEST_LOG;
const record = (obj) => { if (logPath) fs.appendFileSync(logPath, JSON.stringify(obj) + "\n"); };
const send = (obj) => process.stdout.write(JSON.stringify(obj) + "\n");

send({
  type: "hello",
  protocol: 1,
  host: "pi-parity-test",
  family: "pi",
  sdk: { name: "pi --mode rpc", version: "1.0.0" },
  capabilities: [
    "steer", "fork", "rollback", "models", "usage", "readHistory",
    "one_shot", "compact", "setRuntimeMode", "setServiceTier",
    "setPreparedCompaction", "setCompactionPointReporting"
  ],
});

const pending = new Map();
const rl = readline.createInterface({ input: process.stdin });
rl.on("line", (line) => {
  if (!line.trim()) return;
  const req = JSON.parse(line);
  record(req);
  const ok = (result) => send({ type: "response", id: req.id, ok: true, result });
  switch (req.type) {
    case "init": return ok({});
    case "ping": return ok({});
    case "open": return ok({ engineSessionId: req.engineSessionId || "/pi/sessions/parity.jsonl" });
    case "closeSession": return ok(null);
    case "one_shot":
      return ok({
        text: `pi-oneshot:${req.prompt}:${req.model ?? "default"}`,
        status: "finished",
        usage: { inputTokens: 12, outputTokens: 4 },
      });
    case "send": {
      const text = typeof req.message === "string" ? req.message : String(req.message?.text ?? "");
      ok({ runId: `run-${req.id}`, engineSessionId: "/pi/sessions/parity.jsonl" });
      if (text.includes("[ask-perm]")) {
        const requestId = `perm-${req.id}`;
        pending.set(requestId, { sendId: req.id });
        send({
          type: "permission",
          sendId: req.id,
          requestId,
          tool: "bash",
          input: { command: "ls -la" },
        });
        return;
      }
      if (text.includes("[ask-question]")) {
        const requestId = `q-${req.id}`;
        pending.set(requestId, { sendId: req.id });
        send({
          type: "question",
          sendId: req.id,
          requestId,
          tool: "AskUserQuestion",
          input: {
            questions: [
              {
                id: "q1",
                header: "Target",
                question: "Which target?",
                options: [
                  { label: "Alpha", value: "alpha" },
                  { label: "Beta", value: "beta" },
                ],
                multiSelect: false,
              },
            ],
          },
        });
        return;
      }
      send({
        type: "delta",
        sendId: req.id,
        update: { type: "message_update", assistantMessageEvent: { type: "text_delta", delta: "ok" } },
      });
      send({
        type: "runDone",
        sendId: req.id,
        ok: true,
        result: { reason: "completed", threadDisposition: "reusable" },
      });
      return;
    }
    case "respond": {
      const held = pending.get(req.requestId);
      pending.delete(req.requestId);
      ok(null);
      if (held) {
        send({
          type: "delta",
          sendId: held.sendId,
          update: {
            type: "message_update",
            assistantMessageEvent: {
              type: "text_delta",
              delta: `answered:${JSON.stringify(req.decision)}`,
            },
          },
        });
        send({
          type: "runDone",
          sendId: held.sendId,
          ok: true,
          result: { reason: "completed", threadDisposition: "reusable" },
        });
      }
      return;
    }
    case "close":
      ok(null);
      setImmediate(() => process.exit(0));
      return;
    default:
      send({
        type: "response",
        id: req.id,
        ok: false,
        error: { method: req.type, cause: { name: "Unsupported", message: `unsupported ${req.type}`, kind: "unsupported" } },
      });
  }
});
"#;

fn pi_parity_rig() -> Option<(Arc<Pool>, HostDriver, TempDir)> {
    let node = super::node()?;
    let dir = TempDir::new();
    let script = dir.path().join("pi_parity_host.mjs");
    let log = dir.path().join("requests.jsonl");
    std::fs::write(&script, PI_PARITY_HOST_JS).unwrap();
    let spec = HostSpec {
        program: node,
        args: vec![script.into_os_string()],
        env: vec![("ORBYN_TEST_LOG".into(), log.to_string_lossy().into_owned())],
        instance: "pi-parity".into(),
    };
    let pool = Pool::new("pi", spec, fast(), None);
    let known = crate::agents::engines::known::known_engine("pi").expect("pi known");
    let inner = Arc::new(AcpDriver::known(known.as_custom(), known));
    let driver = HostDriver::new(inner, pool.clone(), "/people/bin/pi".into())
        .with_args(vec!["--no-mcp".into()]);
    Some((pool, driver, dir))
}

fn read_log(dir: &TempDir) -> Vec<Value> {
    std::fs::read_to_string(dir.path().join("requests.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

#[tokio::test]
async fn pi_supports_one_shot_and_write_text_over_the_engine_host() {
    let Some((pool, driver, dir)) = pi_parity_rig() else {
        return;
    };
    assert!(driver.supports_one_shot());
    assert!(driver.supports_writing());

    let title = driver
        .one_shot("Summarize thread", Some("anthropic/claude-sonnet-4"))
        .await
        .unwrap();
    assert_eq!(
        title,
        "pi-oneshot:Summarize thread:anthropic/claude-sonnet-4"
    );

    let commit = driver
        .write_text("Write commit message", None)
        .await
        .unwrap();
    assert_eq!(commit, "pi-oneshot:Write commit message:default");

    let requests = read_log(&dir);
    let one_shots: Vec<&Value> = requests
        .iter()
        .filter(|r| r["type"] == "one_shot")
        .collect();
    assert_eq!(one_shots.len(), 2);
    assert_eq!(one_shots[0]["piPath"], "/people/bin/pi");
    assert_eq!(one_shots[0]["args"], serde_json::json!(["--no-mcp"]));
    assert_eq!(one_shots[0]["model"], "anthropic/claude-sonnet-4");
    assert!(
        one_shots[0]["cwd"]
            .as_str()
            .is_some_and(|cwd| cwd.contains("orbyn-probe-"))
    );
    pool.shutdown().await;
}

#[tokio::test]
async fn pi_forwards_runtime_mode_and_service_tier_and_handles_permission_and_question_frames() {
    let Some((pool, driver, dir)) = pi_parity_rig() else {
        return;
    };

    // 1. Permission frame in AutoEdits mode with serviceTier
    let mut run = super::spec("[ask-perm]");
    run.run_dir = dir.path().to_path_buf();
    run.mcp_url = None;
    run.mode = PermissionMode::AutoEdits;
    run.options.insert("serviceTier".into(), "fast".into());
    let mut started = start(&driver, run).await.unwrap();
    let mut text = String::new();
    let mut outcome = None;
    while let Some(event) = started.events.recv().await {
        match event {
            EngineEvent::Permission(ask) => {
                let _ = ask.reply.send(Verdict::Allow);
            }
            EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) => {
                text.push_str(&delta);
            }
            EngineEvent::Finished(end) => {
                outcome = Some(end);
                break;
            }
            _ => {}
        }
    }
    assert_eq!(outcome, Some(EngineOutcome::Completed));
    assert!(text.contains("\"behavior\":\"allow\""), "got {text}");

    // 2. Question frame in Supervised mode
    let mut q_run = super::spec("[ask-question]");
    q_run.run_dir = dir.path().to_path_buf();
    q_run.mcp_url = None;
    q_run.mode = PermissionMode::Supervised;
    let mut q_started = start(&driver, q_run).await.unwrap();
    let mut q_text = String::new();
    let mut q_outcome = None;
    while let Some(event) = q_started.events.recv().await {
        match event {
            EngineEvent::Question(ask) => {
                assert_eq!(ask.questions.len(), 1);
                assert_eq!(ask.questions[0].question, "Which target?");
                let mut answers = BTreeMap::new();
                answers.insert("Which target?".into(), vec!["Alpha".into()]);
                let _ = ask.reply.send(Some(answers));
            }
            EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) => {
                q_text.push_str(&delta);
            }
            EngineEvent::Finished(end) => {
                q_outcome = Some(end);
                break;
            }
            _ => {}
        }
    }
    assert_eq!(q_outcome, Some(EngineOutcome::Completed));
    assert!(q_text.contains("Alpha"), "got {q_text}");

    let requests = read_log(&dir);
    let opens: Vec<&Value> = requests.iter().filter(|r| r["type"] == "open").collect();
    assert_eq!(opens[0]["options"]["runtimeMode"], "auto-edits");
    assert_eq!(opens[0]["options"]["serviceTier"], "fast");
    assert_eq!(opens[1]["options"]["runtimeMode"], "supervised");

    let sends: Vec<&Value> = requests.iter().filter(|r| r["type"] == "send").collect();
    assert_eq!(sends[0]["options"]["runtimeMode"], "auto-edits");
    assert_eq!(sends[0]["options"]["serviceTier"], "fast");
    assert_eq!(sends[1]["options"]["runtimeMode"], "supervised");

    let responds: Vec<&Value> = requests.iter().filter(|r| r["type"] == "respond").collect();
    assert_eq!(responds.len(), 2);
    pool.shutdown().await;
}
