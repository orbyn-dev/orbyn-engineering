use std::path::Path;

use orbyn_contracts::{
    TimeMachineCheckOutcome, TimeMachineReplayRequest, TimeMachineReplayResponse,
    TimeMachineReplayStatus, TimeMachineStepStatus, TimeMachineVerifyProfile,
};
use tokio::sync::watch;

use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::testing::{TempDir, run_git};

fn open_core(repo: &Path) -> (TempDir, Core, String) {
    let data = TempDir::new();
    let mut cfg = CoreConfig::new(data.path().to_owned(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    let core = Core::open(cfg).unwrap();
    let p = fixtures::project(&core, &repo.to_string_lossy(), "TM", true);
    core.store.trust_project(&p.id, "tester").unwrap();
    (data, core, p.id)
}

fn init_repo(r: &Path) {
    run_git(r, &["init", "-q"]);
    run_git(r, &["config", "user.email", "tm@example.com"]);
    run_git(r, &["config", "user.name", "TM"]);
}

fn commit(r: &Path, files: &[(&str, &str)], msg: &str) -> String {
    for (name, txt) in files {
        std::fs::write(r.join(name), txt).unwrap();
    }
    run_git(r, &["add", "."]);
    run_git(r, &["commit", "-q", "-m", msg]);
    String::from_utf8(crate::testing::git(r, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .into()
}

async fn replay(
    core: &Core,
    pid: &str,
    target: &str,
    tip_ref: Option<&str>,
    verify_profile: Option<TimeMachineVerifyProfile>,
) -> TimeMachineReplayResponse {
    let (_tx, rx) = watch::channel(false);
    core.crew_time_machine_replay(
        pid,
        TimeMachineReplayRequest {
            target_commit: target.into(),
            tip_ref: tip_ref.map(str::to_owned),
            max_commits: Some(16),
            timeout_ms: Some(30_000),
            verify_profile,
        },
        rx,
    )
    .await
    .unwrap()
}

fn seed_node_feature_repo(r: &Path) -> [String; 4] {
    init_repo(r);
    let c_base = commit(
        r,
        &[("core.mjs", "export function coreOk() { return true; }\n")],
        "base",
    );
    let c_cache = commit(
        r,
        &[("cache.mjs", "export function cachedVal() { return 42; }\n")],
        "add-cache",
    );
    let c_search = commit(
        r,
        &[
            (
                "search.mjs",
                "export function searchOk(q) { return q.length > 0; }\n",
            ),
            (
                "search.test.mjs",
                "import test from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { searchOk } from \"./search.mjs\";\ntest(\"search\", () => assert.equal(searchOk(\"orbyn\"), true));\n",
            ),
        ],
        "add-search",
    );
    let c_export = commit(
        r,
        &[
            ("cache.mjs", "export function cachedVal() { return 43; }\n"),
            (
                "export.mjs",
                "import { cachedVal } from \"./cache.mjs\";\nexport function runExport() { return cachedVal(); }\n",
            ),
        ],
        "add-export",
    );
    [c_base, c_cache, c_search, c_export]
}

#[tokio::test]
async fn case1_no_verify_profile_never_marks_git_replay_as_verified() {
    let rd = TempDir::new();
    let [_, c_cache, c_search, c_export] = seed_node_feature_repo(rd.path());
    let (_d, core, pid) = open_core(rd.path());

    let resp = replay(&core, &pid, &c_cache, None, None).await;
    assert_eq!(resp.status, TimeMachineReplayStatus::StoppedIncompatible);
    assert!(!resp.git_replay_ok);
    assert_eq!(resp.build_status, TimeMachineCheckOutcome::NotRun);
    assert_eq!(resp.test_status, TimeMachineCheckOutcome::NotRun);
    assert!(!resp.behaviorally_verified);
    assert!(resp.preserved_independent_features.is_empty());
    assert!(resp.verification_commands.is_empty());
    assert_eq!(resp.git_replayed_capabilities.len(), 1);
    assert!(resp.git_replayed_capabilities[0].contains(&c_search[..12]));

    let search_step = resp
        .steps
        .iter()
        .find(|s| s.commit_id == c_search)
        .expect("search step");
    assert_eq!(search_step.status, TimeMachineStepStatus::ReplayedClean);
    assert!(search_step.git_replay_ok);
    assert_eq!(search_step.build_status, TimeMachineCheckOutcome::NotRun);
    assert_eq!(search_step.test_status, TimeMachineCheckOutcome::NotRun);
    assert!(!search_step.behaviorally_verified);
    assert_eq!(resp.first_incompatible_commit.unwrap().commit_id, c_export);
}

#[tokio::test]
async fn case2_node_test_executes_and_verifies_preserved_independent_search() {
    let rd = TempDir::new();
    let [_, c_cache, c_search, _c_export] = seed_node_feature_repo(rd.path());
    let (_d, core, pid) = open_core(rd.path());

    // Replay full history (stops on export conflict, leaving base + search in checkout).
    let resp = replay(
        &core,
        &pid,
        &c_cache,
        None,
        Some(TimeMachineVerifyProfile::NodeTest),
    )
    .await;
    assert_eq!(resp.status, TimeMachineReplayStatus::StoppedIncompatible);
    assert_eq!(resp.build_status, TimeMachineCheckOutcome::Passed);
    assert_eq!(resp.test_status, TimeMachineCheckOutcome::Passed);
    assert!(resp.behaviorally_verified);
    assert!(
        resp.preserved_independent_features
            .iter()
            .any(|f| f.contains(&c_search[..12]))
    );
    assert!(
        resp.verification_commands
            .iter()
            .any(|cmd| cmd.contains("node --test")
                && cmd.contains("search.test.mjs")
                && cmd.contains("exit 0"))
    );

    let search_step = resp.steps.iter().find(|s| s.commit_id == c_search).unwrap();
    assert!(search_step.git_replay_ok);
    assert_eq!(search_step.build_status, TimeMachineCheckOutcome::Passed);
    assert_eq!(search_step.test_status, TimeMachineCheckOutcome::Passed);
    assert!(search_step.behaviorally_verified);

    // Bounded tipRef at c_search sets both git_replay_ok and behaviorally_verified.
    let bounded_resp = replay(
        &core,
        &pid,
        &c_cache,
        Some(&c_search),
        Some(TimeMachineVerifyProfile::NodeTest),
    )
    .await;
    assert_eq!(bounded_resp.status, TimeMachineReplayStatus::CompletedClean);
    assert!(bounded_resp.git_replay_ok);
    assert!(bounded_resp.behaviorally_verified);
}

#[tokio::test]
async fn case3_clean_git_cherry_pick_fails_semantic_test_on_deleted_symbol() {
    let rd = TempDir::new();
    let r = rd.path();
    init_repo(r);
    let _c_base = commit(
        r,
        &[("cache.mjs", "export function baseHelper() { return 1; }\n")],
        "base",
    );
    let c_cache = commit(
        r,
        &[(
            "cache.mjs",
            "export function baseHelper() { return 1; }\nexport function cacheToken() { return 99; }\n",
        )],
        "add-cache-symbol",
    );
    let c_export = commit(
        r,
        &[
            (
                "export.mjs",
                "import { cacheToken } from \"./cache.mjs\";\nexport function runExport() { return cacheToken(); }\n",
            ),
            (
                "export.test.mjs",
                "import test from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { runExport } from \"./export.mjs\";\ntest(\"export\", () => assert.equal(runExport(), 99));\n",
            ),
        ],
        "add-export",
    );
    let (_d, core, pid) = open_core(r);

    let resp = replay(
        &core,
        &pid,
        &c_cache,
        None,
        Some(TimeMachineVerifyProfile::NodeTest),
    )
    .await;

    assert_eq!(resp.status, TimeMachineReplayStatus::CompletedClean);
    assert!(resp.git_replay_ok);
    assert_eq!(resp.build_status, TimeMachineCheckOutcome::Passed);
    assert_eq!(resp.test_status, TimeMachineCheckOutcome::Failed);
    assert!(!resp.behaviorally_verified);
    assert!(resp.preserved_independent_features.is_empty());
    assert!(
        resp.git_replayed_capabilities
            .iter()
            .any(|c| c.contains(&c_export[..12]))
    );
    assert!(
        !resp.unresolved_dependencies.is_empty(),
        "expected unresolved dependency diagnostic, got {:?}",
        resp.unresolved_dependencies
    );
    assert!(
        resp.unresolved_dependencies
            .iter()
            .any(|d| d.contains("cacheToken") || d.contains("cache.mjs")),
        "unexpected unresolved_dependencies: {:?}",
        resp.unresolved_dependencies
    );
}

#[test]
fn request_rejects_arbitrary_command_fields_and_unknown_profiles() {
    assert!(serde_json::from_str::<TimeMachineVerifyProfile>("\"shell\"").is_err());
    assert!(
        serde_json::from_str::<TimeMachineReplayRequest>(
            r#"{"targetCommit":"abc123","verifyCommand":"echo pwn"}"#
        )
        .is_err()
    );
    let ok: TimeMachineReplayRequest =
        serde_json::from_str(r#"{"targetCommit":"abc123","verifyProfile":"nodeTest"}"#).unwrap();
    assert_eq!(ok.verify_profile, Some(TimeMachineVerifyProfile::NodeTest));
}

#[tokio::test]
async fn complexity_empty_node_file_does_not_verify_replay() {
    let dir = TempDir::new();
    std::fs::write(dir.path().join("empty.test.mjs"), "export const value = 1;").unwrap();
    let (_tx, mut cancel) = watch::channel(false);
    let result = super::verify::run_verification(
        TimeMachineVerifyProfile::NodeTest,
        dir.path(),
        &["empty.test.mjs".into()],
        tokio::time::Instant::now() + std::time::Duration::from_secs(30),
        &mut cancel,
    )
    .await;
    assert_eq!(result.build_status, TimeMachineCheckOutcome::Passed);
    assert_eq!(result.test_status, TimeMachineCheckOutcome::Unsupported);
    assert!(!result.behaviorally_verified);
}
