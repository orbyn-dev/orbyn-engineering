//! Real Git + Core integration tests for `Core::evaluate_reality_complexity`.

use std::{collections::BTreeMap, fs, path::Path};

use orbyn_contracts::{CrewRealityRun, RealityCandidateSpec};
use orbyn_crew::complexity::{
    BehavioralEvidence, CandidateRejection::*, ComplexityPolicy, Outcome::*,
};
use tokio::sync::watch;

use crate::crew::reality::tests::{core_with_project, sample_run_request};
use crate::error::CoreError;
use crate::store::NewProject;
use crate::testing::{TempDir, git, run_git};

const BASE: &str = "\
fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(1); } i += 1; } Err(\"x\") }\n\
fn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(2); } i += 1; } Err(\"x\") }\n";
const CALLS: &str = "fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 1) }\nfn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 2) }\n";
const HELPER: &str = "pub fn retry(c: bool, n: u32, ok: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(ok); } i += 1; } Err(\"x\") }\n";
const NO_CANCEL: &str = "fn fetch_user(_c: bool, _n: u32) -> Result<u32, &'static str> { Ok(1) }\nfn fetch_orders(_c: bool, _n: u32) -> Result<u32, &'static str> { Ok(2) }\n";
const SHUFFLE: &str = "fn fetch_user() { h1(); }\nfn fetch_orders() { h2(); }\n";
const DEP_CALLS: &str = "use ::anyhow::Result;\nfn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 1) }\nfn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 2) }\n";
const LEGACY: &str = "fn old() { if true { work(); } }\n";
const SHARED: &[(&str, &str)] = &[("src/client.rs", CALLS), ("src/helper.rs", HELPER)];
const SHUFFLED: &[(&str, &str)] = &[("src/client.rs", SHUFFLE), ("src/shuffle_helper.rs", BASE)];
const NEW_DEP: &[(&str, &str)] = &[("src/client.rs", DEP_CALLS), ("src/dep_helper.rs", HELPER)];
type EvMap = BTreeMap<String, BehavioralEvidence>;
type Branch<'a> = (
    &'a str,
    &'a [(&'a str, &'a str)],
    bool,
    Option<(bool, bool)>,
);
type Repo = (TempDir, crate::Core, String, CrewRealityRun, EvMap);

fn git_text(root: &Path, args: &[&str]) -> String {
    String::from_utf8(git(root, args).stdout)
        .unwrap()
        .trim()
        .to_owned()
}

fn id_of<'a>(run: &'a CrewRealityRun, branch: &str) -> &'a str {
    &run.candidates
        .iter()
        .find(|c| c.worktree_branch == branch)
        .unwrap()
        .id
}

fn setup_repo(branches: &[Branch<'_>]) -> Repo {
    let (dir, core, pid) = core_with_project(true);
    let root = dir.path();
    run_git(root, &["init", "-b", "main"]);
    run_git(root, &["config", "user.name", "Complexity Tester"]);
    run_git(root, &["config", "user.email", "test@example.invalid"]);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/client.rs"), BASE).unwrap();
    fs::write(root.join("src/legacy.rs"), LEGACY).unwrap();
    run_git(root, &["add", "src/client.rs", "src/legacy.rs"]);
    run_git(root, &["commit", "-m", "baseline"]);
    let mut req = sample_run_request(Default::default());
    req.base_revision = git_text(root, &["rev-parse", "HEAD"]);
    for (branch, files, del_legacy, _) in branches {
        run_git(root, &["checkout", "-b", branch, "main"]);
        for (rel, content) in *files {
            fs::write(root.join(rel), content).unwrap();
            run_git(root, &["add", rel]);
        }
        if *del_legacy {
            run_git(root, &["rm", "src/legacy.rs"]);
        }
        run_git(root, &["commit", "-m", branch]);
    }
    run_git(root, &["checkout", "main"]);
    fs::write(root.join("NOTES.md"), "keep working tree untouched\n").unwrap();
    req.candidates = branches
        .iter()
        .map(|(b, _, _, _)| RealityCandidateSpec {
            label: (*b).into(),
            worktree_branch: (*b).into(),
            worktree_path: None,
        })
        .collect();
    let run = core.create_reality_run(&pid, req, "tester").unwrap();
    let beh = branches
        .iter()
        .filter_map(|(b, _, _, ev)| {
            ev.map(|(cancellation_passed, coverage_complete)| {
                (
                    id_of(&run, b).into(),
                    BehavioralEvidence {
                        functional_passed: true,
                        cancellation_passed,
                        checks_disagreed: false,
                        coverage_complete,
                        elapsed_ms: 40,
                        timeout_budget_ms: 200,
                        failed_checks: vec![],
                    },
                )
            })
        })
        .collect();
    (dir, core, pid, run, beh)
}

#[tokio::test]
async fn evaluates_four_branches_anti_gaming_and_preserves_main_and_worktree() {
    let drop_c = [("src/client.rs", NO_CANCEL), ("README.md", "ignored\n")];
    let (dir, core, pid, run, beh) = setup_repo(&[
        ("cand-shared-helper", SHARED, false, Some((true, true))),
        ("cand-drop-cancel", &drop_c, false, Some((false, true))),
        ("cand-shuffle-helper", SHUFFLED, false, Some((true, true))),
        ("cand-new-dep", NEW_DEP, false, Some((true, true))),
    ]);
    let root = dir.path();
    let snap = || {
        format!(
            "{}|{}|{}",
            git_text(root, &["rev-parse", "main"]),
            git_text(root, &["symbolic-ref", "--short", "HEAD"]),
            git_text(root, &["status", "--porcelain"])
        )
    };
    let before = snap();
    let (_tx, cancel) = watch::channel(false);
    let policy = ComplexityPolicy::default();
    let r = core
        .evaluate_reality_complexity(&pid, &run.id, &beh, &policy, cancel)
        .await
        .unwrap();
    assert!(r.human_adoption_required && r.baseline_metrics.total_decision_points == 12);
    assert_eq!(
        r.recommended_candidate_id.as_deref(),
        Some(id_of(&run, "cand-shared-helper"))
    );
    let got = |b| {
        &r.evaluations
            .iter()
            .find(|e| e.candidate_id == id_of(&run, b))
            .unwrap()
            .outcome
    };
    assert_eq!(got("cand-shared-helper"), &RecommendedForHumanAdoption);
    assert_eq!(got("cand-drop-cancel"), &Rejected(BehavioralRegression));
    assert_eq!(
        got("cand-shuffle-helper"),
        &Rejected(ComplexityShuffledIntoHelpers)
    );
    assert_eq!(got("cand-new-dep"), &Rejected(AddedDependencies));
    assert_eq!(snap(), before);
    assert_eq!(
        fs::read_to_string(root.join("src/client.rs")).unwrap(),
        BASE
    );
    assert!(!root.join("src/helper.rs").exists());
}

#[tokio::test]
async fn handles_deleted_file_missing_coverage_cancel_and_non_git_project() {
    let (dir, core, pid, run, beh) = setup_repo(&[
        ("cand-shared-helper", SHARED, false, Some((true, false))),
        ("cand-del-legacy", &[], true, None),
    ]);
    let (tx, cancel) = watch::channel(false);
    let policy = ComplexityPolicy::default();
    let r = core
        .evaluate_reality_complexity(&pid, &run.id, &beh, &policy, cancel.clone())
        .await
        .unwrap();
    assert!(
        r.human_adoption_required
            && r.recommended_candidate_id.is_none()
            && r.baseline_metrics.total_decision_points == 13
    );
    assert!(
        r.evaluations
            .iter()
            .all(|e| e.outcome == UncertainKeepBaseline)
    );
    let ng = core
        .store
        .add_project(NewProject {
            path: &dir.path().join("p").to_string_lossy(),
            name: "P",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&ng.id, "tester").unwrap();
    let ng_run = core
        .create_reality_run(&ng.id, sample_run_request(Default::default()), "tester")
        .unwrap();
    let empty = EvMap::new();
    assert!(matches!(
        core.evaluate_reality_complexity(&ng.id, &ng_run.id, &empty, &policy, cancel.clone())
            .await,
        Err(CoreError::NotGit(_))
    ));
    tx.send(true).unwrap();
    assert!(matches!(
        core.evaluate_reality_complexity(&pid, &run.id, &beh, &policy, cancel)
            .await,
        Err(CoreError::Invalid(_))
    ));
}
