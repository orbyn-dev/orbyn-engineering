//! Pi attachment forwarding (`RunSpec.attachments` -> `HostDriver` `send` `"message"`).

use std::path::PathBuf;
use std::sync::Arc;

#[cfg(unix)]
use orbyn_contracts::{CustomEngine, EngineTier};
use serde_json::{Value, json};

use super::{driver_on_node, fast, node, standin_family, start};
#[cfg(unix)]
use crate::agents::driver::EngineDriver;
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::host::HostDriver;
#[cfg(unix)]
use crate::agents::driver::host::{HostSpec, Pool};
use crate::agents::driver::{EngineOutcome, RunKind, RunSpec};
#[cfg(unix)]
use crate::testing::TempDir;

fn pi_driver(rig: &super::Rig) -> HostDriver {
    let known = crate::agents::engines::known::known_engine("pi").expect("pi is a known engine");
    let inner = Arc::new(AcpDriver::known(known.as_custom(), known));
    HostDriver::new(inner, rig.pool.clone(), "pi".into())
}

fn pi_spec(prompt: &str) -> RunSpec {
    let mut run = super::spec(prompt);
    let dir = std::env::temp_dir().join(format!("orbyn-pi-att-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    run.run_dir = dir;
    run.mcp_url = None;
    run
}

fn raw_requests(rig: &super::Rig) -> Vec<Value> {
    rig.raw()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

#[tokio::test]
async fn pi_send_with_attachments_sends_structured_message_with_paths() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = pi_driver(&rig);
    let mut run = pi_spec("look");
    run.attachments = vec![
        PathBuf::from("/tmp/shot.png"),
        PathBuf::from("/tmp/notes.txt"),
    ];
    let (_, outcome) = start(&driver, run).await.unwrap().outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let send = raw_requests(&rig)
        .into_iter()
        .find(|r| r["type"] == "send")
        .expect("a send frame");
    assert_eq!(
        send["message"],
        json!({
            "text": "context\n\nlook",
            "attachments": ["/tmp/shot.png", "/tmp/notes.txt"],
        })
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn pi_send_without_attachments_keeps_plain_string_message() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = pi_driver(&rig);
    let (_, outcome) = start(&driver, pi_spec("just text"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let send = raw_requests(&rig)
        .into_iter()
        .find(|r| r["type"] == "send")
        .expect("a send frame");
    assert_eq!(send["message"], json!("context\n\njust text"));
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn non_pi_family_with_attachments_keeps_plain_string_user_prompt() {
    let Some(node_bin) = node() else {
        return;
    };
    let Some(rig) = standin_family("claude", &[], fast()) else {
        return;
    };
    let driver = driver_on_node(&rig.pool, &node_bin);
    let mut run = super::spec("hello");
    run.attachments = vec![PathBuf::from("/tmp/shot.png")];
    let (_, outcome) = start(&driver, run).await.unwrap().outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let send = raw_requests(&rig)
        .into_iter()
        .find(|r| r["type"] == "send")
        .expect("a send frame");
    assert_eq!(send["message"], json!("hello"));
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn pi_compact_with_attachments_sends_compact_text_and_attachments() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = pi_driver(&rig);
    let mut run = pi_spec("/compact");
    run.kind = RunKind::Compact;
    run.attachments = vec![PathBuf::from("/tmp/shot.png")];
    let (_, outcome) = start(&driver, run).await.unwrap().outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let send = raw_requests(&rig)
        .into_iter()
        .find(|r| r["type"] == "send")
        .expect("a send frame");
    assert_eq!(
        send["message"],
        json!({
            "text": "/compact",
            "attachments": ["/tmp/shot.png"],
        })
    );
    rig.pool.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn real_pi_host_encodes_attached_images_and_rejects_compact_with_attachments() {
    use std::os::unix::fs::PermissionsExt;

    let Some(node_bin) = node() else {
        return;
    };
    let main = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../engine-host/src/main.mjs");
    if !main.is_file() {
        eprintln!("SKIPPED: engine-host/src/main.mjs is not in this checkout");
        return;
    }

    let dir = TempDir::new();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let session_file = dir.path().join("session.jsonl");
    let pi_log = dir.path().join("pi-commands.jsonl");
    let fake_pi = dir.path().join("fake-pi");
    let png = dir.path().join("shot.png");
    let note = dir.path().join("notes.txt");
    std::fs::write(&png, [1_u8, 2, 3]).unwrap();
    std::fs::write(&note, b"hello from file\n").unwrap();

    let script = format!(
        r#"#!/usr/bin/env node
import {{ appendFileSync }} from "node:fs";
import {{ createInterface }} from "node:readline";

const sessionFile = {session:?};
const logFile = {log:?};
let leaf = "root";
const entries = [];
const write = (obj) => process.stdout.write(`${{JSON.stringify(obj)}}\n`);

createInterface({{ input: process.stdin }}).on("line", (line) => {{
  const cmd = JSON.parse(line);
  appendFileSync(logFile, `${{line}}\n`);
  if (cmd.type === "get_state") {{
    return write({{
      type: "response", command: "get_state", id: cmd.id, success: true,
      data: {{ sessionFile, model: {{ provider: "p", id: "m" }}, thinkingLevel: "high", isStreaming: false, isCompacting: false, pendingMessageCount: 0 }},
    }});
  }}
  if (cmd.type === "get_entries") {{
    return write({{ type: "response", command: "get_entries", id: cmd.id, success: true, data: {{ leafId: leaf, entries }} }});
  }}
  if (cmd.type === "prompt") {{
    leaf = `u-${{entries.length + 1}}`;
    entries.push({{ type: "message", id: leaf, parentId: "root", message: {{ role: "user" }} }});
    write({{ type: "response", command: "prompt", id: cmd.id, success: true, data: {{ disposition: "accepted" }} }});
    write({{ type: "agent_start" }});
    write({{ type: "message_update", assistantMessageEvent: {{ type: "text_delta", contentIndex: 0, delta: "ok" }} }});
    write({{ type: "message_end", message: {{ role: "assistant", usage: {{ input: 2, output: 1, cacheRead: 0, reasoning: 0 }}, stopReason: "stop" }} }});
    write({{ type: "agent_end" }});
    write({{ type: "agent_settled", aborted: false }});
  }}
}});
"#,
        session = session_file.to_string_lossy(),
        log = pi_log.to_string_lossy(),
    );
    std::fs::write(&fake_pi, script).unwrap();
    std::fs::set_permissions(&fake_pi, std::fs::Permissions::from_mode(0o755)).unwrap();

    let pool = Pool::new(
        "pi",
        HostSpec {
            program: node_bin,
            args: vec![main.into_os_string(), "pi".into()],
            env: vec![("ORBYN_ENGINE_HOST_PI".into(), "1".into())],
            instance: "test".into(),
        },
        fast(),
        None,
    );
    let inner: Arc<dyn EngineDriver> = Arc::new(AcpDriver::new(CustomEngine {
        id: "pi".into(),
        name: "Pi".into(),
        tier: EngineTier::Acp,
        target: fake_pi.to_string_lossy().into_owned(),
        args: Vec::new(),
    }));
    let driver = HostDriver::new(inner, pool.clone(), fake_pi.to_string_lossy().into_owned());

    let mut run = pi_spec("look at these");
    run.cwd = work.clone();
    run.checkout = work.clone();
    run.library = work;
    run.run_dir = dir.path().join("run-1");
    run.effort = None;
    run.model = None;
    run.attachments = vec![png.clone(), note.clone()];
    let (_, outcome) = start(&driver, run).await.unwrap().outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);

    let logged: Vec<Value> = std::fs::read_to_string(&pi_log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let prompt_cmd = logged
        .iter()
        .find(|cmd| cmd["type"] == "prompt")
        .expect("a prompt command");
    assert_eq!(
        prompt_cmd["images"],
        json!([{ "type": "image", "data": "AQID", "mimeType": "image/png" }])
    );
    let msg = prompt_cmd["message"].as_str().unwrap();
    assert!(msg.starts_with("context\n\nlook at these"), "{msg}");
    assert!(
        msg.contains(&format!(
            "[Attached image \"shot.png\" is saved at: {}]",
            png.display()
        )),
        "{msg}"
    );
    assert!(
        msg.contains(&format!(
            "[Attached file \"notes.txt\" is saved at: {}]",
            note.display()
        )),
        "{msg}"
    );

    let count_before = logged.len();
    let mut compact = pi_spec("/compact");
    compact.run_id = "run-2".into();
    compact.kind = RunKind::Compact;
    compact.cwd = dir.path().join("work");
    compact.checkout = compact.cwd.clone();
    compact.library = compact.cwd.clone();
    compact.run_dir = dir.path().join("run-2");
    compact.effort = None;
    compact.model = None;
    compact.attachments = vec![png];
    let error = start(&driver, compact)
        .await
        .err()
        .expect("/compact with attachments must fail");
    assert!(
        error.to_string().contains("/compact takes no attachments"),
        "{error}"
    );
    let logged_after: Vec<Value> = std::fs::read_to_string(&pi_log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        !logged_after[count_before..]
            .iter()
            .any(|cmd| matches!(cmd["type"].as_str(), Some("prompt" | "compact"))),
        "nothing reaches Pi on rejected /compact: {:?}",
        &logged_after[count_before..]
    );

    pool.shutdown().await;
}
