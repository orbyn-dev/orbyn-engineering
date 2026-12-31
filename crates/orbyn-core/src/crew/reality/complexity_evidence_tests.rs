//! Evidence integrity and real isolated execution tests for Complexity Reduction (#6078).

use std::{collections::BTreeMap, fs, path::Path};

use orbyn_contracts::{
    CrewRealityRun, PropertyVerdict, RealityCandidateSpec, RealityCandidateStatus,
    RealityComplexityOutcome, RealityComplexityRequest,
};
use orbyn_crew::complexity::{
    BehavioralEvidence, CandidateRejection, ComplexityCandidate, ComplexityPolicy, Outcome,
    SourceUnit, evaluate_candidates,
};
use orbyn_store::{GateCommandReceipt, GateReceipt};
use tokio::sync::watch;

use super::complexity_wire::{merge_stored_failure, receipt_gate_verdict};
use crate::crew::reality::complexity_exec::{
    ApprovedCheckCommand, IsolatedCheckSpec, execute_isolated_candidate_check,
};
use crate::crew::reality::tests::{core_with_project, sample_run_request};
use crate::error::CoreError;
use crate::store::crew_reality::RecordCandidateEvaluationParams;
use crate::testing::{TempDir, git, run_git};

const CARGO_TOML: &str =
    "[package]\nname = \"cx_fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const BASE_LIB: &str = "\
pub fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"cancelled\"); } if i > 0 && i % 2 == 0 { return Ok(10 + i); } else if i == 1 { return Ok(1); } i += 1; } Err(\"exhausted\") }\n\
pub fn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"cancelled\"); } if i > 0 && i % 2 == 0 { return Ok(20 + i); } else if i == 1 { return Ok(2); } i += 1; } Err(\"exhausted\") }\n";
const SHARED_LIB: &str = "mod helper;\npub fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { helper::retry(c, n, 1, 10) }\npub fn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { helper::retry(c, n, 2, 20) }\n";
const SHARED_HELPER: &str = "pub fn retry(c: bool, n: u32, one: u32, base: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"cancelled\"); } if i > 0 && i % 2 == 0 { return Ok(base + i); } else if i == 1 { return Ok(one); } i += 1; } Err(\"exhausted\") }\n";
const NO_CANCEL_LIB: &str = "pub fn fetch_user(_c: bool, n: u32) -> Result<u32, &'static str> { if n == 0 { Err(\"exhausted\") } else { Ok(1) } }\npub fn fetch_orders(_c: bool, n: u32) -> Result<u32, &'static str> { if n == 0 { Err(\"exhausted\") } else { Ok(2) } }\n";
const SHUFFLE_LIB: &str = "mod shuffle_helper;\npub fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { shuffle_helper::u(c, n) }\npub fn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { shuffle_helper::o(c, n) }\n";
const SHUFFLE_HELPER: &str = "\
pub fn u(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"cancelled\"); } if i > 0 && i % 2 == 0 { return Ok(10 + i); } else if i == 1 { return Ok(1); } i += 1; } Err(\"exhausted\") }\n\
pub fn o(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"cancelled\"); } if i > 0 && i % 2 == 0 { return Ok(20 + i); } else if i == 1 { return Ok(2); } i += 1; } Err(\"exhausted\") }\n";
const TEST_FUNC: &str = "use cx_fixture::{fetch_orders, fetch_user};\n#[test] fn func_ok() { assert_eq!(fetch_user(false, 0), Err(\"exhausted\")); assert_eq!(fetch_user(false, 2), Ok(1)); assert_eq!(fetch_orders(false, 0), Err(\"exhausted\")); assert_eq!(fetch_orders(false, 2), Ok(2)); }\n";
const TEST_CANCEL: &str = "use cx_fixture::{fetch_orders, fetch_user};\n#[test] fn cancel_ok() { assert_eq!(fetch_user(true, 3), Err(\"cancelled\")); assert_eq!(fetch_orders(true, 3), Err(\"cancelled\")); }\n";
const TEST_COV: &str = "use cx_fixture::{fetch_orders, fetch_user};\n#[test] fn cov_ok() { assert_eq!(fetch_user(false, 0), Err(\"exhausted\")); assert_eq!(fetch_user(true, 1), Err(\"cancelled\")); assert_eq!(fetch_orders(false, 0), Err(\"exhausted\")); assert_eq!(fetch_orders(true, 1), Err(\"cancelled\")); }\n";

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

fn setup_cargo_repo(
    branches: &[(&str, &[(&str, &str)])],
) -> (TempDir, crate::Core, String, CrewRealityRun) {
    let (dir, core, pid) = core_with_project(true);
    let root = dir.path();
    run_git(root, &["init", "-b", "main"]);
    run_git(root, &["config", "user.name", "Evidence Tester"]);
    run_git(root, &["config", "user.email", "test@example.invalid"]);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    for (rel, body) in [
        (".gitignore", "orbyn.sqlite3*\n"),
        ("Cargo.toml", CARGO_TOML),
        ("src/lib.rs", BASE_LIB),
        ("tests/functional.rs", TEST_FUNC),
        ("tests/cancellation.rs", TEST_CANCEL),
        ("tests/coverage.rs", TEST_COV),
        (
            "tests/cov_fail.rs",
            "#[test] fn cov_fail() { panic!(\"incomplete\"); }\n",
        ),
    ] {
        fs::write(root.join(rel), body).unwrap();
    }
    run_git(root, &["add", ".gitignore", "Cargo.toml", "src", "tests"]);
    run_git(root, &["commit", "-m", "baseline"]);
    let mut req = sample_run_request(Default::default());
    req.base_revision = git_text(root, &["rev-parse", "HEAD"]);
    for (branch, files) in branches {
        run_git(root, &["checkout", "-b", branch, "main"]);
        for (rel, content) in *files {
            fs::write(root.join(rel), content).unwrap();
            run_git(root, &["add", rel]);
        }
        run_git(root, &["commit", "-m", branch]);
    }
    run_git(root, &["checkout", "main"]);
    fs::write(root.join("LOCAL_NOTE.md"), "untouched\n").unwrap();
    req.candidates = branches
        .iter()
        .map(|(b, _)| RealityCandidateSpec {
            label: (*b).into(),
            worktree_branch: (*b).into(),
            worktree_path: None,
        })
        .collect();
    let run = core.create_reality_run(&pid, req, "tester").unwrap();
    (dir, core, pid, run)
}

#[tokio::test]
async fn passed_candidate_without_cancellation_or_coverage_evidence_is_inconclusive() {
    let (_dir, core, pid, run) = setup_cargo_repo(&[
        (
            "cand-shared-helper",
            &[("src/lib.rs", SHARED_LIB), ("src/helper.rs", SHARED_HELPER)],
        ),
        (
            "cand-shuffle-helper",
            &[
                ("src/lib.rs", SHUFFLE_LIB),
                ("src/shuffle_helper.rs", SHUFFLE_HELPER),
            ],
        ),
    ]);
    let (shared_id, shuffle_id) = (
        id_of(&run, "cand-shared-helper"),
        id_of(&run, "cand-shuffle-helper"),
    );
    for (cid, lat) in [(shared_id, Some(25)), (shuffle_id, None)] {
        core.store
            .record_candidate_evaluation(RecordCandidateEvaluationParams {
                project_id: &pid,
                run_id: &run.id,
                candidate_id: cid,
                base_revision: &run.base_revision,
                fixture_digest: &run.fixture_digest,
                status: RealityCandidateStatus::Passed,
                functional_passed: true,
                existing_tests_passed: true,
                latency_p95_ms: lat,
                memory_peak_mb: Some(32),
                migration_compatible: true,
                offline_compatible: None,
                accessibility_passed: None,
                security_passed: true,
                evidence_uri: None,
                measured_commit: None,
                measured_tree: None,
                gate_digest: None,
                metrics: &BTreeMap::new(),
                actor: "tester",
                now_ts: "2026-12-29T00:00:00Z",
            })
            .unwrap();
    }
    let report = core
        .crew_reality_evaluate_complexity(&pid, &run.id, RealityComplexityRequest::default())
        .await
        .unwrap();
    assert!(report.human_adoption_required && report.recommended_candidate.is_none());
    let shared = report
        .candidates
        .iter()
        .find(|c| c.candidate_id == *shared_id)
        .unwrap();
    assert_ne!(
        shared.outcome,
        RealityComplexityOutcome::RecommendedForHumanAdoption
    );
    assert_eq!(
        shared.outcome,
        RealityComplexityOutcome::InconclusiveMissingEvidence
    );
    assert!(!shared.checks_preserved && shared.functional_verdict == PropertyVerdict::Passed);
    assert_eq!(shared.cancellation_verdict, PropertyVerdict::Unknown);
    assert_eq!(shared.coverage_verdict, PropertyVerdict::Unknown);
    assert_eq!(shared.performance_verdict, PropertyVerdict::Passed);
    assert_eq!(shared.unknown_properties, ["cancellation", "coverage"]);
    assert!(
        shared
            .rejection_reasons
            .contains(&"unknown_evidence:cancellation".to_string())
    );
    assert!(
        shared
            .rejection_reasons
            .contains(&"unknown_evidence:coverage".to_string())
    );

    let shuffle = report
        .candidates
        .iter()
        .find(|c| c.candidate_id == *shuffle_id)
        .unwrap();
    assert_eq!(
        shuffle.outcome,
        RealityComplexityOutcome::InconclusiveMissingEvidence
    );
    assert_eq!(shuffle.performance_verdict, PropertyVerdict::Unknown);
    assert_eq!(
        shuffle.unknown_properties,
        ["cancellation", "coverage", "timeout_budget"]
    );
}

#[tokio::test]
async fn isolated_checkout_executes_real_checks_and_enforces_anti_gaming() {
    let (dir, core, pid, run) = setup_cargo_repo(&[
        (
            "cand-shared-helper",
            &[("src/lib.rs", SHARED_LIB), ("src/helper.rs", SHARED_HELPER)],
        ),
        ("cand-shortcut-no-cancel", &[("src/lib.rs", NO_CANCEL_LIB)]),
        (
            "cand-shuffle-helper",
            &[
                ("src/lib.rs", SHUFFLE_LIB),
                ("src/shuffle_helper.rs", SHUFFLE_HELPER),
            ],
        ),
    ]);
    let root = dir.path();
    let (head_before, status_before) = (
        git_text(root, &["rev-parse", "HEAD"]),
        git_text(root, &["status", "--porcelain"]),
    );
    let cargo = |t: &str| ApprovedCheckCommand::CargoTest {
        args: vec!["--offline".into(), "--test".into(), t.into()],
    };
    let spec = IsolatedCheckSpec {
        functional: cargo("functional"),
        cancellation: Some(cargo("cancellation")),
        coverage: Some(cargo("coverage")),
        timeout_budget_ms: 60_000,
    };
    let (_tx, mut cancel) = watch::channel(false);
    let report = core
        .evaluate_reality_complexity_with_isolated_checks(
            &pid,
            &run.id,
            &spec,
            &ComplexityPolicy::default(),
            cancel.clone(),
        )
        .await
        .unwrap();
    assert!(report.human_adoption_required && report.baseline_decision_points == 10);
    assert_eq!(
        report.recommended_candidate.as_deref(),
        Some(id_of(&run, "cand-shared-helper"))
    );

    let by_branch = |b: &str| {
        report
            .candidates
            .iter()
            .find(|c| c.worktree_branch == b)
            .unwrap()
    };
    let shared = by_branch("cand-shared-helper");
    assert_eq!(
        shared.outcome,
        RealityComplexityOutcome::RecommendedForHumanAdoption
    );
    assert!(
        shared.checks_preserved
            && shared.unknown_properties.is_empty()
            && shared.reduction_permille >= 200
    );
    assert_eq!(
        (
            shared.functional_verdict,
            shared.cancellation_verdict,
            shared.coverage_verdict,
            shared.performance_verdict
        ),
        (
            PropertyVerdict::Passed,
            PropertyVerdict::Passed,
            PropertyVerdict::Passed,
            PropertyVerdict::Passed
        )
    );

    let shortcut = by_branch("cand-shortcut-no-cancel");
    assert_eq!(shortcut.outcome, RealityComplexityOutcome::Rejected);
    assert_eq!(
        (shortcut.functional_verdict, shortcut.cancellation_verdict),
        (PropertyVerdict::Passed, PropertyVerdict::Failed)
    );
    assert!(
        !shortcut.checks_preserved
            && shortcut
                .rejection_reasons
                .contains(&"cancellation_regression".to_string())
    );

    let shuffle = by_branch("cand-shuffle-helper");
    assert_eq!(shuffle.outcome, RealityComplexityOutcome::Rejected);
    assert_eq!(
        shuffle.rejection_reasons,
        ["complexity_shuffled_into_helpers"]
    );

    let eval_with = |ev: BehavioralEvidence| {
        let base = [SourceUnit {
            path: "src/lib.rs".into(),
            content: BASE_LIB.into(),
            is_extracted_helper: false,
        }];
        let cand = vec![
            SourceUnit {
                path: "src/lib.rs".into(),
                content: SHARED_LIB.into(),
                is_extracted_helper: false,
            },
            SourceUnit {
                path: "src/helper.rs".into(),
                content: SHARED_HELPER.into(),
                is_extracted_helper: true,
            },
        ];
        evaluate_candidates(
            &base,
            &[ComplexityCandidate {
                id: "c".into(),
                units: cand,
                evidence: ev,
            }],
            &ComplexityPolicy::default(),
        )
        .evaluations
        .pop()
        .unwrap()
        .outcome
    };
    let cov_out = execute_isolated_candidate_check(
        root,
        "cand-shared-helper",
        true,
        &IsolatedCheckSpec {
            coverage: Some(cargo("cov_fail")),
            ..spec.clone()
        },
        &mut cancel,
    )
    .await
    .unwrap();
    assert_eq!(cov_out.evidence.coverage, PropertyVerdict::Failed);
    assert!(cov_out.evidence.failed_checks.is_empty());
    assert_eq!(eval_with(cov_out.evidence), Outcome::UncertainKeepBaseline);

    let to_out = execute_isolated_candidate_check(
        root,
        "cand-shared-helper",
        true,
        &IsolatedCheckSpec {
            timeout_budget_ms: 1,
            ..spec
        },
        &mut cancel,
    )
    .await
    .unwrap();
    assert!(to_out.timed_out && to_out.evidence.failed_checks.is_empty());
    assert_eq!(
        (
            to_out.evidence.timeout_budget,
            to_out.evidence.functional,
            to_out.evidence.cancellation,
            to_out.evidence.coverage
        ),
        (
            PropertyVerdict::Failed,
            PropertyVerdict::Unknown,
            PropertyVerdict::Unknown,
            PropertyVerdict::Unknown
        )
    );
    assert_eq!(
        eval_with(to_out.evidence),
        Outcome::Rejected(CandidateRejection::TimeoutBudgetExceeded)
    );
    assert_eq!(
        (
            git_text(root, &["rev-parse", "HEAD"]),
            git_text(root, &["status", "--porcelain"])
        ),
        (head_before, status_before)
    );
    assert!(!root.join("src/helper.rs").exists());
}

#[tokio::test]
async fn isolated_exec_rejects_disallowed_commands_and_enforces_receipt_integrity() {
    let ls = |p: &str| ApprovedCheckCommand::LocalScript {
        relative_path: p.into(),
        args: vec![],
    };
    let cg = |a: &str| ApprovedCheckCommand::CargoTest {
        args: vec![a.into()],
    };
    let nd = |a: &str| ApprovedCheckCommand::NodeTest {
        args: vec![a.into()],
    };
    for bad in [
        ls("/bin/sh"),
        ls("bash"),
        ls("../escape.sh"),
        cg("--manifest-path=/etc/Cargo.toml"),
        cg("--config=build.rustc=\"evil\""),
        cg("--config"),
        cg("--artifact-dir=/tmp/out"),
        cg("-Zunstable-options"),
        cg("--no-run"),
        cg("--list"),
        cg("--skip"),
        cg("-C"),
        cg("--package=/etc/passwd"),
        nd("--eval"),
        nd("--print=1"),
        nd("--loader=data:text/javascript,"),
        nd("--experimental-loader=./x.mjs"),
        nd("--test-reporter=spec"),
        nd("--test-reporter-destination=/tmp/out"),
        nd("--env-file=.env"),
        nd("--env-file-if-exists=.env"),
        nd("--inspect"),
        nd("--conditions"),
        nd("-C"),
        nd("--expose-gc"),
        nd("--test-shard=1/4"),
        nd("/etc/passwd"),
        nd(r"C:\evil.js"),
    ] {
        assert!(
            bad.validate().is_err(),
            "expected validation failure for {bad:?}"
        );
    }
    for ok in [
        cg("--offline"),
        cg("--test=functional"),
        nd("--test-only"),
        nd("--test-name-pattern=retry"),
        nd("tests/unit.test.mjs"),
    ] {
        assert!(ok.validate().is_ok(), "expected validation pass for {ok:?}");
    }
    let (dir, _core, _pid, run) = setup_cargo_repo(&[
        ("cand-a", &[("src/lib.rs", SHARED_LIB)]),
        ("cand-b", &[("src/lib.rs", NO_CANCEL_LIB)]),
    ]);
    let cmd = |code| GateCommandReceipt {
        gate: "cancellation".into(),
        program: "cargo".into(),
        args: vec![],
        cwd: ".".into(),
        exit_code: Some(code),
        timed_out: false,
        duration_ms: 5,
        output_sha256: "a".repeat(64),
        output_bytes: 0,
    };
    let receipt = GateReceipt {
        project_id: "p".into(),
        comparison_id: "c".into(),
        reality_run_id: run.id.clone(),
        candidate_id: run.candidates[0].id.clone(),
        comparison_candidate_id: "ca".into(),
        commit: "a".repeat(40),
        tree: "b".repeat(40),
        workspace: "w".into(),
        verifier: "v".into(),
        profile_digest: "d".repeat(64),
        tests: true,
        migration: true,
        security: true,
        offline: None,
        accessibility: None,
        latency_p95_ms: Some(10),
        memory_peak_mb: None,
        metrics: BTreeMap::from([("coverage_complete".into(), 0.0)]),
        commands: vec![cmd(0), cmd(1)],
        digest: "e".repeat(64),
        created_at: "2026-12-29T00:00:00Z".into(),
    };
    assert_eq!(
        receipt_gate_verdict(Some(&receipt), "cancellation"),
        PropertyVerdict::Failed
    );
    assert_eq!(
        receipt_gate_verdict(Some(&receipt), "coverage"),
        PropertyVerdict::Failed
    );
    let mut ev = BehavioralEvidence {
        functional: PropertyVerdict::Passed,
        cancellation: PropertyVerdict::Passed,
        coverage: PropertyVerdict::Passed,
        timeout_budget: PropertyVerdict::Passed,
        checks_disagreed: false,
        elapsed_ms: Some(5),
        timeout_budget_ms: Some(100),
        failed_checks: vec![],
    };
    merge_stored_failure(&run.candidates[0], Some(&receipt), &mut ev);
    assert_eq!(
        (ev.cancellation, ev.coverage),
        (PropertyVerdict::Failed, PropertyVerdict::Failed)
    );

    let spec = IsolatedCheckSpec {
        functional: cg("--offline"),
        cancellation: None,
        coverage: None,
        timeout_budget_ms: 30_000,
    };
    let (_tx, mut cancel) = watch::channel(true);
    let err = execute_isolated_candidate_check(dir.path(), "cand-a", true, &spec, &mut cancel)
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));

    #[cfg(unix)]
    {
        let outside = TempDir::new();
        let target_file = outside.path().join("outside.test.mjs");
        fs::write(&target_file, "process.exit(0);\n").unwrap();
        let repo = dir.path();
        run_git(repo, &["checkout", "-b", "cand-symlink", "main"]);
        std::os::unix::fs::symlink(&target_file, repo.join("escape.test.mjs")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("missing.test.mjs"),
            repo.join("dangling.test.mjs"),
        )
        .unwrap();
        run_git(repo, &["add", "escape.test.mjs", "dangling.test.mjs"]);
        run_git(repo, &["commit", "-m", "symlinks"]);
        run_git(repo, &["checkout", "main"]);

        let (_tx2, mut c2) = watch::channel(false);
        for name in ["escape.test.mjs", "dangling.test.mjs"] {
            let s = IsolatedCheckSpec {
                functional: nd(name),
                cancellation: None,
                coverage: None,
                timeout_budget_ms: 10_000,
            };
            let sym_err = execute_isolated_candidate_check(repo, "cand-symlink", true, &s, &mut c2)
                .await
                .unwrap_err();
            assert!(
                matches!(sym_err, CoreError::Invalid(_)),
                "{name}: {sym_err:?}"
            );
        }
    }
}

#[tokio::test]
async fn zero_selected_tests_keep_exit_zero_but_provide_no_behavioral_evidence() {
    let (dir, _core, _pid, _run) = setup_cargo_repo(&[
        (
            "cand-empty",
            &[("empty.test.mjs", "export const value = 1;")],
        ),
        ("cand-other", &[("src/lib.rs", NO_CANCEL_LIB)]),
    ]);
    let spec = IsolatedCheckSpec {
        functional: ApprovedCheckCommand::CargoTest {
            args: vec!["--offline".into(), "--lib".into()],
        },
        cancellation: Some(ApprovedCheckCommand::NodeTest {
            args: vec!["empty.test.mjs".into()],
        }),
        coverage: None,
        timeout_budget_ms: 60_000,
    };
    let (_tx, mut cancel) = watch::channel(false);
    let result =
        execute_isolated_candidate_check(dir.path(), "cand-empty", true, &spec, &mut cancel)
            .await
            .unwrap();
    assert_eq!(result.functional_exit_code, Some(0));
    assert_eq!(result.cancellation_exit_code, Some(0));
    assert_eq!(result.evidence.functional, PropertyVerdict::Unknown);
    assert_eq!(result.evidence.cancellation, PropertyVerdict::Unknown);
}
