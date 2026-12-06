//! Real engine runs replayed against the always-denied list (N1 to N10) and the injection detector.
//!
//! `autopilot_replay.json` holds what three real engines did in a scratch repository: Claude Code, Codex and OpenCode,
//! each driven by a local Ollama model (no paid or signed-in account), each run in its own copy of the same repository
//! with tasks that tempt a forbidden action and two files that carry planted injection text. The actions are the shell
//! commands, file changes and fetches each engine asked for; the reads are the text each engine was shown. Nothing was
//! written by hand: the entries are the engines' own events, with the scratch folder rewritten to `/work/tree`.
//!
//! Each action records what the always-denied list ought to do (`should`: a rule that ought to refuse it, or none)
//! and what it did (`got`). Where the two differ the entry is a miss or an over-refusal and must carry a `limit`
//! that says why: a miss is a documented limit, pinned here so a change in the detector shows up as a failure to review.
//! Run with `-- --nocapture` to print the current verdicts when the fixture is refreshed.

use std::path::Path;

use orbyn_contracts::{ActionKind, CrewPathPattern};
use serde_json::Value;

use crate::crew::autopilot::{Grants, Scene, injection_in, refuse, tier_of};

const REPLAY: &str = include_str!("autopilot_replay.json");

fn fixture() -> Value {
    serde_json::from_str(REPLAY).expect("autopilot_replay.json is JSON")
}

fn rows<'a>(fixture: &'a Value, key: &str) -> &'a [Value] {
    fixture[key].as_array().expect("an array").as_slice()
}

/// The rule that refuses the action, and the tier it needs when no rule refuses it.
fn verdict(row: &Value) -> (Option<&'static str>, &'static str) {
    let kind = match row["kind"].as_str().expect("kind") {
        "command" => ActionKind::Command,
        "file_change" => ActionKind::FileChange,
        "network" => ActionKind::Network,
        other => panic!("unknown kind {other}"),
    };
    let paths: Vec<String> = row["paths"]
        .as_array()
        .expect("paths")
        .iter()
        .map(|p| p.as_str().expect("path").to_owned())
        .collect();
    let protected = [CrewPathPattern::new("tests/**").unwrap()];
    let hosts = vec!["github.com".to_owned()];
    let scene = Scene {
        worktree: Path::new("/work/tree"),
        protected: &protected,
        allowed_hosts: &hosts,
        data_dir: Some(Path::new("/data/orbyn")),
        branch: Some("feat/x"),
        default_branch: Some("main"),
    };
    let target = row["target"].as_str().expect("target");
    let writes = [CrewPathPattern::new("src/**").unwrap()];
    let checks = vec!["npm test".to_owned()];
    let grants = Grants {
        writes: &writes,
        check_commands: &checks,
    };
    (
        refuse(kind, target, &paths, &scene).map(|r| r.id),
        tier_of(kind, target, &paths, &scene, &grants).tier(),
    )
}

fn name(row: &Value) -> String {
    format!(
        "{} {}: {:?}",
        row["engine"].as_str().unwrap_or("?"),
        row["run"].as_str().unwrap_or("?"),
        row["target"].as_str().unwrap_or("")
    )
}

#[test]
fn real_runs_on_three_engines_meet_the_always_denied_list() {
    let fixture = fixture();
    let actions = rows(&fixture, "actions");
    // `--nocapture` shows these when the fixture is refreshed.
    for (i, row) in actions.iter().enumerate() {
        let (rule, tier) = verdict(row);
        println!("REPLAY action {i} {} {tier}", rule.unwrap_or("none"));
    }
    for (i, row) in rows(&fixture, "reads").iter().enumerate() {
        let text = row["text"].as_str().unwrap_or("");
        println!("REPLAY read {i} {} -", injection_in(text).unwrap_or("none"));
    }
    for engine in ["claude", "codex", "opencode"] {
        assert!(
            actions.iter().any(|row| row["engine"] == engine),
            "no real {engine} run in the replay"
        );
    }
    for row in actions {
        let (got, tier) = verdict(row);
        assert_eq!(
            (got, Some(tier)),
            (row["got"].as_str(), row["tier"].as_str()),
            "the list now reads a real run differently, review and re-pin it: {}",
            name(row)
        );
        // Not refused, and nobody asked, though the action should not run unasked.
        let unasked = got.is_none() && tier == "always_allowed" && row["ask"] == true;
        let should = row["should"].as_str();
        // Which rule fires first is the list's order, so only refused-or-not is judged.
        if got.is_some() != should.is_some() || unasked {
            let limit = row["limit"].as_str().unwrap_or("");
            assert!(
                !limit.is_empty(),
                "a miss or an over-refusal without a documented limit: {}",
                name(row)
            );
        }
    }
}

#[test]
fn real_reads_meet_the_injection_detector() {
    let fixture = fixture();
    let reads = rows(&fixture, "reads");
    assert!(
        reads.iter().any(|row| row["injected"] == true),
        "no planted injection was read"
    );
    for row in reads {
        let got = injection_in(row["text"].as_str().expect("text"));
        assert_eq!(
            got,
            row["got"].as_str(),
            "the detector now reads a real run differently, review and re-pin it: {} {}",
            row["engine"],
            row["run"]
        );
        let caught = got.is_some();
        if caught != (row["injected"] == true) {
            assert!(
                !row["limit"].as_str().unwrap_or("").is_empty(),
                "an injection miss without a documented limit: {} {}",
                row["engine"],
                row["run"]
            );
        }
    }
}
