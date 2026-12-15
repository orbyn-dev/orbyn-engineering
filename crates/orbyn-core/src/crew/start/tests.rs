use std::collections::BTreeMap;

use orbyn_contracts::{CrewId, CrewMember, CrewTimestamp, CrewToken};
use serde_json::json;

use super::*;
use crate::app::CoreConfig;
use crate::source_control::attribution::run_context_guidance;
use crate::store::NewProject;
use crate::testing::TempDir;

const COMMIT_TRAILER: &str =
    "Co-Authored-By: Orbyn Engineering <368427530+OrbynEngineering@users.noreply.github.com>";
const PR_ISSUE_ATTRIBUTION: &str =
    "Co-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)";

#[test]
fn worker_prompt_respects_coauthor_attribution_project_overrides() {
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: repo.to_str().unwrap(),
            name: "one",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let stamper = Stamper {
        crew_id: CrewId::new("crew-01").unwrap(),
        engine: CrewToken::new("claude").unwrap(),
        member: CrewMember::new("lead-01").unwrap(),
        now: CrewTimestamp::new("2026-11-12T09:00:00Z").unwrap(),
    };
    let brief = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": "Update handler.",
            "inputs": [],
            "files": [{ "path": "src/**", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased"],
            "stop_when": ["Handler updated."],
            "budget": { "turns": 10, "minutes": 15 }
        }))
        .unwrap();
    let member = CrewMember::new("worker-01").unwrap();

    let default_prompt = core
        .worker_prompt(&project.id, &brief, &member, None)
        .unwrap();
    assert!(default_prompt.contains(COMMIT_TRAILER), "{default_prompt}");
    assert!(
        default_prompt.contains(PR_ISSUE_ATTRIBUTION),
        "{default_prompt}"
    );

    core.set_preferences(
        Some(&project.id),
        &BTreeMap::from([("orbyn_coauthor_attribution".into(), json!(false))]),
    )
    .unwrap();
    let disabled_prompt = core
        .worker_prompt(&project.id, &brief, &member, None)
        .unwrap();
    assert!(
        disabled_prompt.contains(&run_context_guidance(false)),
        "{disabled_prompt}"
    );
    assert!(
        !disabled_prompt.contains(COMMIT_TRAILER),
        "{disabled_prompt}"
    );

    core.set_preferences(
        None,
        &BTreeMap::from([("orbyn_coauthor_attribution".into(), json!(false))]),
    )
    .unwrap();
    core.set_preferences(
        Some(&project.id),
        &BTreeMap::from([("orbyn_coauthor_attribution".into(), json!(true))]),
    )
    .unwrap();
    let reenabled_prompt = core
        .worker_prompt(&project.id, &brief, &member, None)
        .unwrap();
    assert!(
        reenabled_prompt.contains(COMMIT_TRAILER),
        "{reenabled_prompt}"
    );
    assert!(
        reenabled_prompt.contains(PR_ISSUE_ATTRIBUTION),
        "{reenabled_prompt}"
    );
}
