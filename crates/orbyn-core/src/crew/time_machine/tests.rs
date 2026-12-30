use std::collections::BTreeSet;
use std::path::Path;

use orbyn_contracts::{TimeMachineCheckOutcome, TimeMachineReplayRequest, TimeMachineReplayStatus};
use orbyn_crew::time_machine::{MAX_REPLAY_COMMITS, ReplayStepOutcome, TimeMachineStatus};
use tokio::sync::watch;

use super::{
    AUTONOMOUS_REPLAY_MAX_COMMITS, AUTONOMOUS_REPLAY_TIMEOUT_MS, DisposableReplayReport,
    DisposableReplayRequest, MAX_REPLAY_TIMEOUT_MS, TempCheckoutDir,
    plan_regression_replay_trigger,
};
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::error::{CoreError, Result};
use crate::testing::{TempDir, git, run_git};

fn open_core(trusted: bool, is_git: bool, repo: &Path) -> (TempDir, Core, String) {
    let data = TempDir::new();
    let mut cfg = CoreConfig::new(data.path().to_owned(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    let core = Core::open(cfg).unwrap();
    let p = fixtures::project(&core, &repo.to_string_lossy(), "P", is_git);
    if trusted {
        core.store.trust_project(&p.id, "tester").unwrap();
    }
    (data, core, p.id)
}

fn setup() -> (TempDir, TempDir, Core, String, [String; 4]) {
    let rd = TempDir::new();
    let r = rd.path();
    run_git(r, &["init", "-q"]);
    run_git(r, &["config", "user.email", "p@e.com"]);
    run_git(r, &["config", "user.name", "P"]);
    let w = |f: &str, txt: &str| std::fs::write(r.join(f), txt).unwrap();
    let cm = |m: &str| {
        run_git(r, &["add", "."]);
        run_git(r, &["commit", "-q", "-m", m]);
        String::from_utf8(git(r, &["rev-parse", "HEAD"]).stdout)
            .unwrap()
            .trim()
            .into()
    };
    w("core.txt", "v1\n");
    w("pipeline.rs", "fn r() {\n init();\n}\n");
    let c1 = cm("base");
    w("cache.rs", "fn get() -> i32 { 1 }\n");
    w("pipeline.rs", "fn r() {\n cache::get();\n init();\n}\n");
    let c2 = cm("add-cache");
    w("search.rs", "fn q() -> bool { true }\n");
    let c3 = cm("add-search");
    w("cache.rs", "fn get() -> i32 { 2 }\n");
    w(
        "pipeline.rs",
        "fn r() {\n export(cache::get());\n init();\n}\n",
    );
    let c4 = cm("add-export");
    let (d, core, pid) = open_core(true, true, r);
    (rd, d, core, pid, [c1, c2, c3, c4])
}

async fn go(c: &Core, id: &str, t: &str, m: u32, cancel: bool) -> Result<DisposableReplayReport> {
    let (tx, rx) = watch::channel(cancel);
    if !cancel {
        drop(tx);
    }
    let req = DisposableReplayRequest {
        target_commit: t.into(),
        max_commits: m,
        timeout_secs: 60,
        verify_profile: None,
    };
    c.replay_alternative_history(id, req, rx).await
}

#[tokio::test]
async fn pilot_replay_preserves_independent_commit_stops_on_conflict_and_never_mutates_source() {
    let (rd, _d, core, pid, [_, c_cache, c_search, c_export]) = setup();
    let repo = rd.path();
    let (h0, r0) = (
        git(repo, &["rev-parse", "HEAD"]).stdout,
        git(repo, &["rev-list", "--all"]).stdout,
    );
    let p0 = std::fs::read(repo.join("pipeline.rs")).unwrap();
    let r = go(&core, &pid, &c_cache, 16, false).await.unwrap();
    let s = &r.summary;

    assert_eq!(s.status, TimeMachineStatus::StoppedIncompatible);
    assert!(!s.source_history_mutated && !r.temp_checkout_path.exists());
    assert!(r.replayed_clean_files.contains(&"search.rs".into()));
    assert!(
        r.surviving_tree_paths.contains(&"search.rs".into())
            && !r.surviving_tree_paths.contains(&"cache.rs".into())
    );
    assert_eq!(
        r.surviving_tree_paths.iter().collect::<BTreeSet<_>>().len(),
        r.surviving_tree_paths.len()
    );
    assert_eq!(s.steps[0].outcome, ReplayStepOutcome::OmittedTarget);
    assert_eq!(s.steps[1].commit_id, c_search);
    assert_eq!(
        s.steps[1].outcome,
        ReplayStepOutcome::ReplayedClean {
            git_replay_ok: true,
            build_status: TimeMachineCheckOutcome::NotRun,
            test_status: TimeMachineCheckOutcome::NotRun,
            behaviorally_verified: false,
        }
    );
    assert!(!s.behaviorally_verified);
    assert_eq!(s.build_status, TimeMachineCheckOutcome::NotRun);
    assert_eq!(s.test_status, TimeMachineCheckOutcome::NotRun);
    assert_eq!(s.surviving_capabilities.len(), 1);
    let inc = s.first_incompatible_commit.as_ref().unwrap();
    assert_eq!(inc.commit_id, c_export);
    let j = serde_json::to_string(&inc.outcome).unwrap();
    assert!((j.contains("cache.rs") || j.contains("pipeline.rs")) && j.contains(&c_export));
    assert!(r.conflict_hunks.values().any(|v| v.contains("<<<<<<<")));
    assert!(!s.read_only_dependency_trace.is_empty());
    assert!(!r.direct_revert_clean && !r.direct_revert_conflicts.is_empty());
    assert!(
        s.baseline_comparison
            .current_tip
            .lost_capabilities
            .iter()
            .any(|c| c.contains(&c_cache[..12]))
    );
    assert_eq!(git(repo, &["rev-parse", "HEAD"]).stdout, h0);
    assert_eq!(git(repo, &["rev-list", "--all"]).stdout, r0);
    assert_eq!(std::fs::read(repo.join("pipeline.rs")).unwrap(), p0);
}

#[tokio::test]
async fn cancellation_temp_drop_merge_and_gates_behave_safely() {
    let (rd, _d, core, pid, [_, c_cache, _, _]) = setup();
    let repo = rd.path();
    let temp = TempCheckoutDir::create().unwrap();
    let cp = temp.clone_path();
    std::fs::create_dir_all(&cp).unwrap();
    assert!(cp.exists());
    drop(temp);
    assert!(!cp.exists());

    let can = go(&core, &pid, &c_cache, 16, true).await.unwrap();
    assert_eq!(can.summary.status, TimeMachineStatus::StoppedAmbiguous);
    assert!(!can.temp_checkout_path.exists() && can.summary.surviving_capabilities.is_empty());
    let cap = go(&core, &pid, &c_cache, 1, false).await.unwrap();
    assert_eq!(cap.summary.status, TimeMachineStatus::StoppedAmbiguous);
    assert!(
        cap.summary.surviving_capabilities.is_empty()
            && !cap.summary.read_only_dependency_trace.is_empty()
    );

    assert!(matches!(
        go(&core, &pid, "-bad", 4, false).await,
        Err(CoreError::Invalid(_))
    ));
    let (_d2, u, up) = open_core(false, true, repo);
    assert!(matches!(
        go(&u, &up, &c_cache, 4, false).await,
        Err(CoreError::FolderUntrusted)
    ));
    let (_d3, ng, np) = open_core(true, false, repo);
    assert!(matches!(
        go(&ng, &np, &c_cache, 4, false).await,
        Err(CoreError::NotGit(_))
    ));

    run_git(repo, &["checkout", "-q", "-b", "side", &c_cache]);
    std::fs::write(repo.join("side.txt"), "s\n").unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-q", "-m", "side"]);
    run_git(repo, &["checkout", "-q", "-"]);
    run_git(repo, &["merge", "--no-ff", "-q", "-m", "m", "side"]);
    let m = go(&core, &pid, &c_cache, 16, false).await.unwrap();
    assert_eq!(m.summary.status, TimeMachineStatus::StoppedAmbiguous);
    assert!(m.summary.surviving_capabilities.is_empty());
    let mt = go(&core, &pid, "HEAD", 16, false).await.unwrap();
    assert_eq!(mt.summary.status, TimeMachineStatus::StoppedAmbiguous);
}

#[tokio::test]
async fn wire_adapter_maps_replay_supports_tip_ref_and_enforces_limits() {
    let (_rd, _d, core, pid, [_, c_cache, c_search, c_export]) = setup();
    let (_tx, rx) = watch::channel(false);

    // Replaying only up to c_search omits c_cache cleanly while preserving search.rs.
    let clean = core
        .crew_time_machine_replay(
            &pid,
            TimeMachineReplayRequest {
                target_commit: c_cache.clone(),
                tip_ref: Some(c_search.clone()),
                max_commits: None,
                timeout_ms: None,
                verify_profile: None,
            },
            rx.clone(),
        )
        .await
        .unwrap();
    assert_eq!(clean.status, TimeMachineReplayStatus::CompletedClean);
    assert!(clean.git_replay_ok);
    assert_eq!(clean.build_status, TimeMachineCheckOutcome::NotRun);
    assert_eq!(clean.test_status, TimeMachineCheckOutcome::NotRun);
    assert!(!clean.behaviorally_verified);
    assert!(clean.preserved_independent_features.is_empty());
    assert_eq!(clean.git_replayed_capabilities.len(), 1);
    assert_eq!(clean.target_commit, c_cache);
    assert!(clean.source_repo_untouched);
    assert!(clean.first_incompatible_commit.is_none());
    assert!(clean.conflict_files.is_empty());
    assert!(clean.surviving_tree_paths.contains(&"search.rs".into()));
    assert!(!clean.surviving_tree_paths.contains(&"cache.rs".into()));
    assert_eq!(clean.surviving_capabilities.len(), 1);
    assert!(clean.surviving_capabilities[0].contains(&c_search[..12]));
    assert!(clean.direct_revert_comparison.clean);

    // Full tip (HEAD) stops at c_export with structured conflict details.
    let incompat = core
        .crew_time_machine_replay(
            &pid,
            TimeMachineReplayRequest {
                target_commit: c_cache.clone(),
                tip_ref: None,
                max_commits: Some(16),
                timeout_ms: Some(30_000),
                verify_profile: None,
            },
            rx.clone(),
        )
        .await
        .unwrap();
    assert_eq!(
        incompat.status,
        TimeMachineReplayStatus::StoppedIncompatible
    );
    assert!(!incompat.git_replay_ok);
    assert!(!incompat.behaviorally_verified);
    assert!(incompat.source_repo_untouched);
    let first = incompat.first_incompatible_commit.as_ref().unwrap();
    assert_eq!(first.commit_id, c_export);
    assert!(!incompat.conflict_files.is_empty());
    assert!(!incompat.dependency_trace.is_empty());
    assert!(!incompat.direct_revert_comparison.clean);
    assert!(!incompat.direct_revert_comparison.conflict_files.is_empty());

    // Reject invalid bounds and unsafe tip_ref.
    for bad in [
        TimeMachineReplayRequest {
            target_commit: c_cache.clone(),
            tip_ref: None,
            max_commits: Some(0),
            timeout_ms: None,
            verify_profile: None,
        },
        TimeMachineReplayRequest {
            target_commit: c_cache.clone(),
            tip_ref: None,
            max_commits: Some(MAX_REPLAY_COMMITS as u32 + 1),
            timeout_ms: None,
            verify_profile: None,
        },
        TimeMachineReplayRequest {
            target_commit: c_cache.clone(),
            tip_ref: None,
            max_commits: None,
            timeout_ms: Some(0),
            verify_profile: None,
        },
        TimeMachineReplayRequest {
            target_commit: c_cache,
            tip_ref: Some("-bad".into()),
            max_commits: None,
            timeout_ms: None,
            verify_profile: None,
        },
    ] {
        assert!(matches!(
            core.crew_time_machine_replay(&pid, bad, rx.clone()).await,
            Err(CoreError::Invalid(_))
        ));
    }
}

#[test]
fn autonomous_trigger_planner_gates_on_reproducible_or_explicit_and_caps_budget() {
    assert!(plan_regression_replay_trigger("abc1234", None, false, false).is_none());
    assert!(plan_regression_replay_trigger("-bad", None, true, true).is_none());
    assert!(plan_regression_replay_trigger("abc1234", Some("../bad"), true, false).is_none());

    let repro = plan_regression_replay_trigger("abc1234", None, true, false).unwrap();
    assert_eq!(repro.target_commit, "abc1234");
    assert_eq!(repro.tip_ref, None);
    assert_eq!(repro.max_commits, Some(AUTONOMOUS_REPLAY_MAX_COMMITS));
    assert_eq!(repro.timeout_ms, Some(AUTONOMOUS_REPLAY_TIMEOUT_MS));
    assert!(repro.max_commits.unwrap() <= MAX_REPLAY_COMMITS as u32);
    assert!(repro.timeout_ms.unwrap() <= MAX_REPLAY_TIMEOUT_MS);

    let explicit = plan_regression_replay_trigger("def5678", Some("main"), false, true).unwrap();
    assert_eq!(explicit.target_commit, "def5678");
    assert_eq!(explicit.tip_ref.as_deref(), Some("main"));
    assert!(explicit.max_commits.unwrap() <= MAX_REPLAY_COMMITS as u32);
    assert!(explicit.timeout_ms.unwrap() <= MAX_REPLAY_TIMEOUT_MS);
}
