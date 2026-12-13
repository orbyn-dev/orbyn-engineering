//! The fake lead learns the worker commits from Crew results. Every engine uses
//! its assigned checkout, including when one Builder handles both tasks in order.
use std::path::Path;

use serde_json::{Value, json};

use super::{CodexState, command, delegate, inspect, join_workers};

fn git(root: &Path, args: &[&str]) -> String {
    let out = command("git")
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn write_part(root: &Path, file: &str, port: &str, handoff: bool) -> String {
    if file == "docs.txt" {
        assert_eq!(git(root, &["show", "HEAD:server.txt"]), "ready server.txt");
    }
    std::fs::write(root.join(file), format!("ready {file}\n")).unwrap();
    // The harness verifies the dirty checkouts before allowing either commit.
    join_workers(port, Some(file.as_bytes()[0]));
    if handoff {
        // The sandboxed Builder has no access to the Git index.
        return format!("Edited {file}\nRESULT: DONE");
    }
    git(root, &["add", "--", file]);
    git(root, &["commit", "-qm", file, "--", file]);
    format!("Commit {}\nRESULT: DONE", git(root, &["rev-parse", "HEAD"]))
}

pub(super) fn turn(state: &CodexState, script: &str) -> Option<String> {
    let (mode, port) = script.split_once(' ')?;
    let parallel = mode.starts_with("auto-");
    let mode = mode.strip_prefix("auto-").unwrap_or(mode);
    let root = state.cwd.as_deref().expect("driver supplied a checkout");
    let prompt = &state.prompt;
    if prompt.contains("executing delegated task") {
        for file in ["server.txt", "client.txt", "docs.txt"] {
            if prompt.contains(&format!("[write-{file}]")) {
                return Some(write_part(root, file, port, parallel && mode != "team"));
            }
        }
        if prompt.contains("[check-pair]") {
            if parallel {
                inspect(state, root, &["grep", "-q", "ready", "HEAD"]);
                for file in ["server.txt", "client.txt"] {
                    assert_eq!(
                        git(root, &["show", &format!("HEAD:{file}")]),
                        format!("ready {file}")
                    );
                }
            } else {
                inspect(
                    state,
                    root,
                    &["ls-files", "--error-unmatch", "server.txt", "client.txt"],
                );
            }
            return Some("Both export files tracked.\nVERDICT: PASS".into());
        }
        if prompt.contains("[review-pair]") {
            let range = prompt
                .split("Run exactly git diff ")
                .nth(1)?
                .split_whitespace()
                .next()?;
            inspect(state, root, &["diff", range]);
            return Some("Reviewed both export changes.\nVERDICT: APPROVE".into());
        }
        return None;
    }
    let url = state.mcp_url.as_deref()?;
    if prompt.contains("<crew-bot-results ") {
        if mode != "team" {
            let status = delegate(url, json!({"action":"status"}), false);
            advance(url, root, &status["goal"], mode, parallel);
        }
    } else if prompt.contains("Build paired export") {
        let plan = if mode == "team" {
            Value::Null
        } else {
            let mut steps = vec![
                json!({"id":"server","kind":"work","title":"Export data","depends_on":[]}),
                json!({"id":"client","kind":"work","title":"Download action","depends_on":[]}),
            ];
            let mut required = vec!["server", "client"];
            if mode == "successor" {
                steps.push(json!({"id":"docs","kind":"work","title":"Document server","depends_on":["server"]}));
                required.push("docs");
            }
            for gate in ["check", "review"] {
                steps.push(json!({"id":gate,"kind":gate,"title":format!("{gate} export"),"depends_on":required}));
            }
            delegate(url, json!({"action":"plan","steps":steps}), false)
        };
        for step in ["server", "client"] {
            let bot = if parallel || mode == "one-builder" || step == "server" {
                "builder-a"
            } else {
                "builder-b"
            };
            let file = format!("{step}.txt");
            let paths = match mode {
                "overlap" => vec![file.clone(), "shared.txt".into()],
                "unscoped" if step == "server" => vec![],
                _ => vec![file.clone()],
            };
            let mut args =
                json!({"bot":bot,"prompt":format!("[write-{file}]"),"owned_paths":paths});
            if parallel {
                args["parallel"] = json!(true);
            }
            if mode != "team" {
                args["goal_id"] = plan["goal"]["id"].clone();
                args["step_id"] = json!(step);
                args["reason"] = json!(format!("Assign the {step} implementation to {bot}"));
            }
            delegate(url, args, false);
        }
    } else {
        return None;
    }
    Some("Recorded the next export decision.".into())
}

fn advance(url: &str, root: &Path, goal: &Value, mode: &str, automatic: bool) {
    let successor = mode == "successor";
    let attempts = goal["attempts"].as_array().expect("goal attempts");
    let id = &goal["id"];
    if successor && attempts.len() == 2 && attempts[0]["state"] == "succeeded" {
        delegate(
            url,
            json!({"goal_id":id,"step_id":"docs","bot":"builder-a",
            "prompt":"[write-docs.txt]", "owned_paths":["docs.txt"], "reason":"Document the finished server in its own checkout"}),
            false,
        );
        return;
    }
    if attempts.iter().any(|a| a["state"] != "succeeded") {
        return;
    }
    let expected = if successor { 3 } else { 2 };
    match attempts.len() {
        n if n == expected => {
            if automatic {
                let integrate = || delegate(url, json!({"action":"integrate","goal_id":id}), false);
                let head = integrate()["head"].clone();
                assert_eq!(head, git(root, &["rev-parse", "HEAD"]));
                assert_eq!(integrate()["head"], head, "retry changed the integration");
                assert_eq!(head, git(root, &["rev-parse", "HEAD"]));
            } else {
                for attempt in attempts {
                    // Only the deliberately unscoped control lacks a scoped Git receipt.
                    let tip = if mode == "unscoped" && attempt["step_id"] == "server" {
                        attempt["evidence"]
                            .as_str()
                            .unwrap()
                            .lines()
                            .next()
                            .unwrap()
                            .strip_prefix("Commit ")
                            .unwrap()
                    } else {
                        attempt["writer_head"]
                            .as_str()
                            .expect("service-observed writer commit")
                    };
                    assert!(
                        matches!(tip.len(), 40 | 64) && tip.bytes().all(|b| b.is_ascii_hexdigit())
                    );
                    git(root, &["merge", "--no-edit", "--no-ff", tip]);
                }
            }
            for (step, bot) in [("check", "tester"), ("review", "reviewer")] {
                delegate(
                    url,
                    json!({"goal_id":id, "step_id":step, "bot":bot,
                    "prompt":format!("[{step}-pair]"), "reason":"Inspect the combined patch"}),
                    false,
                );
            }
        }
        n if n == expected + 2 => {
            delegate(
                url,
                json!({"action":"complete","goal_id":id,"summary":"Export verified."}),
                false,
            );
        }
        _ => panic!("unexpected export wake: {goal}"),
    }
}
