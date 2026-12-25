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

#[tokio::test]
async fn launch_route_invalid_and_fix_failure_do_not_strand_task_or_leak_leases() {
    use std::sync::Arc;

    use orbyn_contracts::{LeaseState, RouteRole};

    use crate::crew::tests::support::harness::{Turn, brief, key, world};
    use crate::store::CrewFix;

    let stamp_pair = |crew_id: &str| {
        let stamper = Stamper {
            crew_id: CrewId::new(crew_id).unwrap(),
            engine: CrewToken::new("alpha").unwrap(),
            member: CrewMember::new("lead-01").unwrap(),
            now: CrewTimestamp::new("2026-11-12T09:00:00Z").unwrap(),
        };
        let b = stamper.brief(&brief(json!({}))).unwrap();
        let k = stamper.answer_key(&key(), &b.id).unwrap();
        (b, k)
    };

    // 1. RouteFailure::Invalid must move the created task out of `briefed` to `needs_person`.
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let lead = w.core.store.thread(&w.lead).unwrap();
    let (b1, k1) = stamp_pair(&w.lead);
    let res = w
        .core
        .launch_crew_task(Launch {
            lead: &lead,
            now: CrewTimestamp::new("2026-11-12T09:00:00Z").unwrap(),
            brief: b1,
            key: k1,
            role: Some(RouteRole::Builder),
            lane: Some(CrewToken::new("code").unwrap()),
            lane_keeps_lead: false,
            author_engine: Some(CrewToken::new("alpha").unwrap()),
            prefix: "w",
            prompt: None,
            links: Links::default(),
        })
        .await;
    assert!(res.is_err(), "mismatched role/lane must return Invalid");
    let tasks = w.core.store.crew_tasks_in_crew(&w.lead).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(
        tasks[0].0.state, "needs_person",
        "RouteFailure::Invalid must not leave task stranded in briefed"
    );

    // 2. Failure in add_crew_fix after lease grants must release leases and move to needs_person.
    let w2 = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let lead2 = w2.core.store.thread(&w2.lead).unwrap();
    let (b2, k2) = stamp_pair(&w2.lead);
    rusqlite::Connection::open(w2.core.config.data_dir.join("orbyn.sqlite3"))
        .unwrap()
        .execute_batch("DROP TABLE crew_fixes")
        .unwrap();
    let res2 = w2
        .core
        .launch_crew_task(Launch {
            lead: &lead2,
            now: CrewTimestamp::new("2026-11-12T09:00:00Z").unwrap(),
            brief: b2,
            key: k2,
            role: Some(RouteRole::Builder),
            lane: None,
            lane_keeps_lead: false,
            author_engine: Some(CrewToken::new("alpha").unwrap()),
            prefix: "w",
            prompt: None,
            links: Links {
                fix: Some(CrewFix {
                    finding_id: "f-1".into(),
                    subject_id: "s-1".into(),
                    fix_task_id: "t-fix".into(),
                    fingerprint: "fp-1".into(),
                }),
                ..Links::default()
            },
        })
        .await;
    assert!(res2.is_err(), "dropped crew_fixes table must fail launch");
    let tasks2 = w2.core.store.crew_tasks_in_crew(&w2.lead).unwrap();
    assert_eq!(tasks2.len(), 1);
    assert_eq!(tasks2[0].0.state, "needs_person");
    let leases = w2.core.store.crew_leases(&tasks2[0].0.id).unwrap();
    assert!(!leases.is_empty(), "expected granted leases to exist");
    assert_eq!(
        leases.last().map(|l| l.state),
        Some(LeaseState::Released),
        "granted leases must be released on add_crew_fix failure: {leases:?}"
    );
}
