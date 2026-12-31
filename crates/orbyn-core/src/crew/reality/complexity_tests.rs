//! Real Git + Core integration tests for `Core::evaluate_reality_complexity`.

use std::{collections::BTreeMap, fs, path::Path};

use orbyn_contracts::{
    CrewRealityRun, PropertyVerdict, RealityCandidateSpec, RealityCandidateStatus,
    RealityComplexityMeasuredCheck, RealityComplexityOutcome, RealityComplexityRequest,
};
use orbyn_crew::complexity::{
    BehavioralEvidence, CandidateRejection::*, ComplexityPolicy, Outcome::*,
};
use tokio::sync::watch;

use crate::crew::reality::complexity::{
    ComplexityTriggerReason, should_trigger_complexity_reduction,
};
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
    // Keep the byte-for-byte preservation check independent of host checkout defaults.
    run_git(root, &["config", "--local", "core.autocrlf", "false"]);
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
                        functional: PropertyVerdict::Passed,
                        cancellation: if cancellation_passed {
                            PropertyVerdict::Passed
                        } else {
                            PropertyVerdict::Failed
                        },
                        coverage: if coverage_complete {
                            PropertyVerdict::Passed
                        } else {
                            PropertyVerdict::Failed
                        },
                        timeout_budget: PropertyVerdict::Passed,
                        checks_disagreed: false,
                        elapsed_ms: Some(40),
                        timeout_budget_ms: Some(200),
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
    let eval_of = |branch| {
        r.evaluations
            .iter()
            .find(|e| e.candidate_id == id_of(&run, branch))
            .unwrap()
    };
    assert_eq!(eval_of("cand-shared-helper").outcome, UncertainKeepBaseline);
    let del_eval = eval_of("cand-del-legacy");
    assert_eq!(del_eval.outcome, InconclusiveMissingEvidence);
    assert_eq!(
        del_eval.unknown_properties,
        vec![
            "functional".to_string(),
            "cancellation".to_string(),
            "coverage".to_string(),
            "timeout_budget".to_string(),
        ]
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

#[tokio::test]
async fn crew_reality_evaluate_complexity_enforces_gates_read_only_and_human_adoption() {
    let drop_c = [("src/client.rs", NO_CANCEL), ("README.md", "ignored\n")];
    let (dir, mut core, pid, run, _) = setup_repo(&[
        ("cand-shared-helper", SHARED, false, None),
        ("cand-drop-cancel", &drop_c, false, None),
        ("cand-shuffle-helper", SHUFFLED, false, None),
        ("cand-new-dep", NEW_DEP, false, None),
    ]);
    let root = dir.path();
    let head_before = git_text(root, &["rev-parse", "HEAD"]);
    let status_before = git_text(root, &["status", "--porcelain"]);
    let check = |cand: &str, cancel: bool| RealityComplexityMeasuredCheck {
        candidate: cand.into(),
        functional_passed: true,
        cancellation_passed: cancel,
        checks_disagreed: false,
        coverage_complete: true,
        elapsed_ms: 40,
        timeout_budget_ms: None,
        failed_checks: vec![],
    };
    let req = RealityComplexityRequest {
        min_decision_reduction_pct: Some(20),
        candidate_branches: None,
        touched_paths: Some(vec!["src/".into()]),
        measured_checks: Some(vec![
            check("cand-shared-helper", true),
            check("cand-drop-cancel", false),
            check("cand-shuffle-helper", true),
            check("cand-new-dep", true),
        ]),
        budget_ms: Some(200),
    };
    let report = core
        .crew_reality_evaluate_complexity(&pid, &run.id, req.clone())
        .await
        .unwrap();
    assert!(report.human_adoption_required);
    assert_eq!(report.run_id, run.id);
    assert_eq!(report.baseline_decision_points, 12);
    assert_eq!(
        report.recommended_candidate.as_deref(),
        Some(id_of(&run, "cand-shared-helper"))
    );
    let cand = |branch: &str| {
        report
            .candidates
            .iter()
            .find(|c| c.worktree_branch == branch)
            .unwrap()
    };
    let shared = cand("cand-shared-helper");
    assert_eq!(
        shared.outcome,
        RealityComplexityOutcome::RecommendedForHumanAdoption
    );
    assert!(shared.checks_preserved && shared.rejection_reasons.is_empty());
    assert_eq!(shared.total_decision_points, 6);
    assert_eq!(shared.helper_decision_points, 6);

    let unsafe_cut = cand("cand-drop-cancel");
    assert_eq!(unsafe_cut.outcome, RealityComplexityOutcome::Rejected);
    assert!(!unsafe_cut.checks_preserved);
    assert!(
        unsafe_cut
            .rejection_reasons
            .iter()
            .any(|r| r == "behavioral_regression")
    );

    let shuffle = cand("cand-shuffle-helper");
    assert_eq!(shuffle.outcome, RealityComplexityOutcome::Rejected);
    assert!(shuffle.checks_preserved);
    assert_eq!(shuffle.total_decision_points, 12);
    assert_eq!(
        shuffle.rejection_reasons,
        vec!["complexity_shuffled_into_helpers".to_string()]
    );

    let new_dep = cand("cand-new-dep");
    assert_eq!(new_dep.outcome, RealityComplexityOutcome::Rejected);
    assert_eq!(new_dep.added_dependencies, vec!["anyhow".to_string()]);
    assert_eq!(
        new_dep.rejection_reasons,
        vec!["added_dependencies".to_string()]
    );

    // Subsetting by candidateBranches works without mutating repo or working tree.
    let subset = core
        .crew_reality_evaluate_complexity(
            &pid,
            &run.id,
            RealityComplexityRequest {
                candidate_branches: Some(vec!["cand-shared-helper".into()]),
                measured_checks: Some(vec![check("cand-shared-helper", true)]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(subset.candidates.len(), 1);
    assert!(subset.human_adoption_required);
    assert_eq!(git_text(root, &["rev-parse", "HEAD"]), head_before);
    assert_eq!(git_text(root, &["status", "--porcelain"]), status_before);

    // Missing project and Crew Preview off return NotFound.
    assert!(matches!(
        core.crew_reality_evaluate_complexity("missing-project", &run.id, req.clone())
            .await,
        Err(CoreError::NotFound(_))
    ));
    core.config.crew_preview = false;
    assert!(matches!(
        core.crew_reality_evaluate_complexity(&pid, &run.id, req)
            .await,
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn autonomous_trigger_adapter_evaluates_events_without_auto_adoption() {
    assert!(should_trigger_complexity_reduction(false, 8, 12).is_none());
    assert!(should_trigger_complexity_reduction(true, 0, 12).is_none());
    assert!(should_trigger_complexity_reduction(false, 5, 0).is_none());

    let completed = should_trigger_complexity_reduction(true, 8, 12).unwrap();
    assert_eq!(completed.reason, ComplexityTriggerReason::FeatureCompleted);
    assert!(completed.human_adoption_required && !completed.auto_adopt);
    assert_eq!(completed.max_candidates, 4);
    assert_eq!(completed.request.min_decision_reduction_pct, Some(20));

    let threshold = should_trigger_complexity_reduction(false, 12, 12).unwrap();
    assert_eq!(threshold.reason, ComplexityTriggerReason::ThresholdExceeded);
    assert!(threshold.human_adoption_required && !threshold.auto_adopt);

    let both = should_trigger_complexity_reduction(true, 16, 12).unwrap();
    assert_eq!(
        both.reason,
        ComplexityTriggerReason::FeatureCompletedAndThresholdExceeded
    );
    assert!(both.human_adoption_required && !both.auto_adopt);
}

#[tokio::test]
async fn stored_failures_and_added_helpers_cannot_be_bypassed_by_request_fields() {
    use crate::store::crew_reality::RecordCandidateEvaluationParams;

    let (_dir, core, pid, run, _) = setup_repo(&[
        ("cand-shared-helper", SHARED, false, None),
        ("cand-shuffle-helper", SHUFFLED, false, None),
    ]);
    let shared_id = id_of(&run, "cand-shared-helper").to_owned();
    let shuffle_id = id_of(&run, "cand-shuffle-helper").to_owned();

    let record = |rid: &str, cid: &str, status: RealityCandidateStatus, sec_ok: bool| {
        core.store
            .record_candidate_evaluation(RecordCandidateEvaluationParams {
                project_id: &pid,
                run_id: rid,
                candidate_id: cid,
                base_revision: &run.base_revision,
                fixture_digest: &run.fixture_digest,
                status,
                functional_passed: true,
                existing_tests_passed: true,
                latency_p95_ms: Some(25),
                memory_peak_mb: Some(64),
                migration_compatible: true,
                offline_compatible: Some(true),
                accessibility_passed: Some(true),
                security_passed: sec_ok,
                evidence_uri: None,
                measured_commit: None,
                measured_tree: None,
                gate_digest: None,
                metrics: &BTreeMap::new(),
                actor: "tester",
                now_ts: "2026-12-29T00:00:00Z",
            })
            .unwrap();
    };

    // Blocking 1 & 2: stored Failed (even with gates=true) and stored Passed with security_passed=false.
    record(&run.id, &shared_id, RealityCandidateStatus::Failed, true);
    record(&run.id, &shuffle_id, RealityCandidateStatus::Passed, false);

    let pass_check = |cand: &str, budget: Option<u64>| RealityComplexityMeasuredCheck {
        candidate: cand.into(),
        functional_passed: true,
        cancellation_passed: true,
        checks_disagreed: false,
        coverage_complete: true,
        elapsed_ms: 10,
        timeout_budget_ms: budget,
        failed_checks: vec![],
    };

    // Polish 1: refs/heads/ prefix in measuredChecks.candidate matches consistently.
    let report = core
        .crew_reality_evaluate_complexity(
            &pid,
            &run.id,
            RealityComplexityRequest {
                measured_checks: Some(vec![
                    pass_check("refs/heads/cand-shared-helper", None),
                    pass_check(&shuffle_id, None),
                ]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(report.recommended_candidate.is_none());
    let shared_r = report
        .candidates
        .iter()
        .find(|c| c.candidate_id == shared_id)
        .unwrap();
    assert_eq!(shared_r.outcome, RealityComplexityOutcome::Rejected);
    assert!(!shared_r.checks_preserved);
    assert!(
        shared_r
            .rejection_reasons
            .contains(&"behavioral_regression".to_string())
    );
    let shuffle_r = report
        .candidates
        .iter()
        .find(|c| c.candidate_id == shuffle_id)
        .unwrap();
    assert_eq!(shuffle_r.outcome, RealityComplexityOutcome::Rejected);
    assert!(!shuffle_r.checks_preserved);

    // Blocking 3: u64::MAX timeoutBudgetMs is rejected instead of saturating past TimedOut.
    assert!(matches!(
        core.crew_reality_evaluate_complexity(
            &pid,
            &run.id,
            RealityComplexityRequest {
                measured_checks: Some(vec![pass_check(&shared_id, Some(u64::MAX))]),
                ..Default::default()
            },
        )
        .await,
        Err(CoreError::Invalid(_))
    ));

    // Polish 3: newly added helper file outside touchedPaths is still measured.
    let mut req2 = sample_run_request(Default::default());
    req2.base_revision = run.base_revision.clone();
    req2.candidates = vec![
        RealityCandidateSpec {
            label: "cand-shared-helper".into(),
            worktree_branch: "cand-shared-helper".into(),
            worktree_path: None,
        },
        RealityCandidateSpec {
            label: "cand-shuffle-helper".into(),
            worktree_branch: "cand-shuffle-helper".into(),
            worktree_path: None,
        },
    ];
    let run2 = core.create_reality_run(&pid, req2, "tester").unwrap();
    let shared2_id = id_of(&run2, "cand-shared-helper").to_owned();
    let shuffle2_id = id_of(&run2, "cand-shuffle-helper").to_owned();
    record(&run2.id, &shared2_id, RealityCandidateStatus::Passed, true);
    record(
        &run2.id,
        &shuffle2_id,
        RealityCandidateStatus::TimedOut,
        true,
    );
    let scoped = core
        .crew_reality_evaluate_complexity(
            &pid,
            &run2.id,
            RealityComplexityRequest {
                touched_paths: Some(vec!["src/client.rs".into()]),
                measured_checks: Some(vec![
                    pass_check(&shared2_id, Some(200)),
                    pass_check(&shuffle2_id, Some(200)),
                ]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let scoped_shared = scoped
        .candidates
        .iter()
        .find(|c| c.candidate_id == shared2_id)
        .unwrap();
    assert_eq!(scoped_shared.helper_decision_points, 6);
    assert_eq!(scoped_shared.total_decision_points, 6);
    let scoped_shuffle = scoped
        .candidates
        .iter()
        .find(|c| c.candidate_id == shuffle2_id)
        .unwrap();
    assert_eq!(scoped_shuffle.helper_decision_points, 12);
    assert_eq!(scoped_shuffle.outcome, RealityComplexityOutcome::Rejected);
    assert_eq!(
        scoped_shuffle.rejection_reasons,
        vec!["timeout_budget_exceeded".to_string()]
    );
}
