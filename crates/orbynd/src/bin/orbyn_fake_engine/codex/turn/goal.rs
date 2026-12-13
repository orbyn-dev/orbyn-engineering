//! Test-only script for the live service goal test. Workers perform real Git operations on
//! the fixture checkout. The lead sees only MCP responses, never the database or test state.

mod builders;

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::{CodexState, codex_note};
use crate::shared::{command, mcp_call, record_launch};

pub(super) fn scripted_turn(state: &CodexState) -> Option<String> {
    let log = PathBuf::from(std::env::var_os("ORBYN_FAKE_LAUNCH_FILE")?);
    if let Ok(script) = std::fs::read_to_string(log.with_file_name("crew-builders-scripted")) {
        return builders::turn(state, &script);
    }
    let port = std::fs::read_to_string(log.with_file_name("crew-goal-scripted")).ok()?;
    let prompt = &state.prompt;
    let checkout = log.with_file_name("project");
    if prompt.contains("executing delegated task") {
        let answer = if prompt.contains("[goal-build]") {
            join_workers(&port, None);
            commit(&checkout, "pending");
            "Added the invoice fixture.\nRESULT: DONE"
        } else if prompt.contains("[goal-research]") {
            join_workers(&port, None);
            "The invoice must be approved.\nRESULT: DONE"
        } else if prompt.contains("[goal-fix]") {
            commit(&checkout, "approved");
            "Corrected the invoice state.\nRESULT: DONE"
        } else if prompt.contains("[goal-check]") {
            // A first-run nonzero Git exit must defeat even this optimistic claim.
            inspect(
                state,
                &checkout,
                &["grep", "-q", "approved", "HEAD", "--", "invoice.txt"],
            );
            "Invoice checked.\nVERDICT: PASS"
        } else if prompt.contains("[goal-review]") {
            let range = prompt
                .split("Run exactly git diff ")
                .nth(1)?
                .split_whitespace()
                .next()?;
            inspect(state, &checkout, &["diff", range]);
            "Inspected the invoice change.\nVERDICT: APPROVE"
        } else {
            return None;
        };
        return Some(answer.into());
    }
    let url = state.mcp_url.as_deref()?;
    if prompt.contains("<crew-bot-results ") {
        let status = delegate(url, json!({"action":"status"}), false);
        dispatch(url, &status["goal"]);
    } else if prompt.contains("Run as a Crew goal\nObjective: Fix invoice status") {
        let plan = delegate(
            url,
            json!({"action":"plan","steps":[
                {"id":"build","kind":"work","title":"Add invoice status","depends_on":[]},
                {"id":"research","kind":"work","title":"Confirm expected status","depends_on":[]},
                {"id":"check","kind":"check","title":"Check invoice","depends_on":["build","research"]},
                {"id":"review","kind":"review","title":"Review invoice","depends_on":["build","research"]}
            ]}),
            false,
        );
        dispatch(url, &plan["goal"]);
    } else {
        return None;
    }
    Some("Recorded the next decision.".into())
}

fn delegate(url: &str, args: Value, expect_denied: bool) -> Value {
    let (code, response) = mcp_call(
        url,
        1,
        "tools/call",
        json!({"name":"crew_delegate","arguments":args}),
    );
    let reply = &response["result"];
    let text = reply["content"][0]["text"].as_str().unwrap_or("null");
    let error = reply["isError"].as_bool().unwrap_or(false);
    record_launch(
        "crew-goal-call",
        &[args.to_string(), error.to_string(), text.into()],
    );
    assert_eq!(code, 200, "{response}");
    assert_eq!(error, expect_denied, "{response}");
    serde_json::from_str(text).expect("Crew response JSON")
}

fn dispatch(url: &str, goal: &Value) {
    let id = goal["id"].as_str().expect("admitted goal");
    let start = |step: &str, bot: &str, prompt: &str, refused: bool| {
        let paths = if step == "build" {
            vec!["invoice.txt"]
        } else {
            vec![]
        };
        delegate(
            url,
            json!({"goal_id":id,"step_id":step,"bot":bot,"prompt":prompt,
            "reason":format!("Use the configured {bot} for {step}"),"owned_paths":paths}),
            refused,
        );
    };
    let complete =
        || json!({"action":"complete","goal_id":id,"summary":"Invoice verified and reviewed."});
    let attempts = goal["attempts"].as_array().expect("goal history");
    match attempts.len() {
        0 => {
            start("check", "tester", "[goal-check]", true);
            start("build", "builder", "[goal-build]", false);
            start("research", "researcher", "[goal-research]", false);
        }
        2 | 5 => {
            start("check", "tester", "[goal-check]", false);
            start("review", "reviewer", "[goal-review]", false);
        }
        4 => {
            delegate(url, complete(), true);
            start("build", "builder", "[goal-fix]", false);
        }
        7 => {
            delegate(url, complete(), false);
        }
        _ => panic!("unexpected goal wake: {goal}"),
    }
}

/// Neither worker can finish until the test has seen both start.
fn join_workers(port: &str, label: Option<u8>) {
    let mut barrier =
        TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse::<u16>().unwrap())).unwrap();
    barrier
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    if let Some(label) = label {
        barrier.write_all(&[label]).unwrap();
    }
    let mut release = [0];
    barrier
        .read_exact(&mut release)
        .expect("release goal workers");
}

fn commit(root: &Path, state: &str) {
    std::fs::write(root.join("invoice.txt"), format!("{state}\n")).unwrap();
    for args in [
        &["add", "--", "invoice.txt"][..],
        &["commit", "-qm", state, "--", "invoice.txt"],
    ] {
        let output = command("git")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
}

fn inspect(state: &CodexState, root: &Path, args: &[&str]) {
    let mut item = json!({
        "type":"commandExecution","id":"goal-inspect","command":format!("git {}", args.join(" ")),
        "cwd":root,"commandActions":[],"status":"inProgress"
    });
    codex_note(state, "item/started", json!({"item":item}));
    let output = command("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    item["status"] = json!(if output.status.success() {
        "completed"
    } else {
        "failed"
    });
    item["exitCode"] = json!(output.status.code().unwrap_or(1));
    item["aggregatedOutput"] = json!(String::from_utf8_lossy(&output.stdout));
    codex_note(state, "item/completed", json!({"item":item}));
}
