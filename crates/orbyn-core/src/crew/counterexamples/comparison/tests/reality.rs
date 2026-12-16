//! Counterexamples ↔ Reality producer integration tests.
//!
//! These tests use a real Git repository with four real clean worktrees, real branch refs,
//! real merge commits and real independent gate commands. The browser observation frames come
//! from the deterministic `VariantRunner` test double (not real browser execution); the separate
//! `reality_e2e` spec exercises the real browser runner and four built trees. Test-double results
//! are never reported as real execution evidence.
use std::path::{Path, PathBuf};

use super::*;
use crate::crew::counterexamples::reality::{GateCommand, GateProfile, RealityCandidateMap};
use orbyn_contracts::{
    ComparisonCandidate, CrewRealityRun, RealityCandidateSpec, RealityEvaluationCriteria,
    RealityRunStatus, StartRealityRunRequest,
};

pub(super) fn git(root: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Counterexamples Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "Counterexamples Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

pub(super) struct Fixture {
    pub(super) _dir: TempDir,
    pub(super) core: Arc<Core>,
    pub(super) project: String,
    pub(super) repo: PathBuf,
    pub(super) scenario: CounterexampleScenario,
    pub(super) run: CrewRealityRun,
    pub(super) base: String,
    pub(super) a: String,
    pub(super) b: String,
    pub(super) combined: String,
    pub(super) a_workspace: String,
    pub(super) b_workspace: String,
}

pub(super) fn canonical(path: &Path) -> String {
    crate::util::canonicalize(path)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// Builds a real repository with base main, candidate branches `reality/candidate-a`/`-b`, a real
/// `a_then_b` merge commit and four detached clean worktrees; then creates a trusted project, an
/// active Counterexamples scenario and a proposed Reality run naming those branches/worktrees.
pub(super) fn build_fixture(
    criteria: RealityEvaluationCriteria,
    time_budget_secs: u32,
    declared_a: bool,
) -> Fixture {
    let dir = TempDir::new();
    let core = open(&dir.path().join("data"));
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "Counterexamples Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    std::fs::write(repo.join("README.md"), "base\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "base"]);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["checkout", "-q", "-b", "reality/candidate-a"]);
    std::fs::write(repo.join("a.txt"), "candidate a\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "candidate a"]);
    let a = git(&repo, &["rev-parse", "HEAD"]);
    git(
        &repo,
        &["checkout", "-q", "-b", "reality/candidate-b", "main"],
    );
    std::fs::write(repo.join("b.txt"), "candidate b\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "candidate b"]);
    let b = git(&repo, &["rev-parse", "HEAD"]);
    git(
        &repo,
        &[
            "checkout",
            "-q",
            "-b",
            "reality/combined",
            "reality/candidate-a",
        ],
    );
    git(
        &repo,
        &[
            "merge",
            "--no-ff",
            "-m",
            "merge A then B",
            "reality/candidate-b",
        ],
    );
    let combined = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["checkout", "-q", "main"]);
    let tree = |commit: &str| git(&repo, &["rev-parse", &format!("{commit}^{{tree}}")]);
    let base_wt = dir.path().join("wt-base");
    let a_wt = dir.path().join("wt-a");
    let b_wt = dir.path().join("wt-b");
    let combined_wt = dir.path().join("wt-combined");
    for (path, commit) in [
        (&base_wt, &base),
        (&a_wt, &a),
        (&b_wt, &b),
        (&combined_wt, &combined),
    ] {
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                &path.to_string_lossy(),
                commit,
            ],
        );
    }
    let a_workspace = canonical(&a_wt);
    let b_workspace = canonical(&b_wt);
    let project = fixtures::project(&core, &repo.to_string_lossy(), "Reality", true);
    core.store.trust_project(&project.id, "test").unwrap();
    let scenario = create(&core, &project.id);
    let run = core
        .create_reality_run(
            &project.id,
            StartRealityRunRequest {
                title: "Compare two loading fixes".into(),
                requirement: "Keep review identity while loading".into(),
                base_revision: base.clone(),
                fixture_digest: scenario.fixture_digest.clone(),
                criteria,
                time_budget_secs,
                spend_budget_cents: 100,
                candidates: vec![
                    RealityCandidateSpec {
                        label: "A blank while loading".into(),
                        worktree_branch: "reality/candidate-a".into(),
                        worktree_path: declared_a.then(|| a_workspace.clone()),
                    },
                    RealityCandidateSpec {
                        label: "B keep labelled previous review".into(),
                        worktree_branch: "reality/candidate-b".into(),
                        worktree_path: Some(b_workspace.clone()),
                    },
                ],
            },
            "person",
        )
        .unwrap();
    let _ = (tree, &base_wt, &combined_wt);
    Fixture {
        _dir: dir,
        core,
        project: project.id,
        repo,
        scenario,
        run,
        a,
        b,
        combined,
        a_workspace,
        b_workspace,
        base,
    }
}

pub(super) fn real_trees(fixture: &Fixture) -> RealTrees {
    let tree = |commit: &str| git(&fixture.repo, &["rev-parse", &format!("{commit}^{{tree}}")]);
    RealTrees {
        base: RealTree {
            commit: fixture.base.clone(),
            tree: tree(&fixture.base),
            workspace: canonical(&fixture._dir.path().join("wt-base")),
        },
        a: RealTree {
            commit: fixture.a.clone(),
            tree: tree(&fixture.a),
            workspace: fixture.a_workspace.clone(),
        },
        b: RealTree {
            commit: fixture.b.clone(),
            tree: tree(&fixture.b),
            workspace: fixture.b_workspace.clone(),
        },
        combined: RealTree {
            commit: fixture.combined.clone(),
            tree: tree(&fixture.combined),
            workspace: canonical(&fixture._dir.path().join("wt-combined")),
        },
    }
}

pub(super) fn reality_candidate<'a>(
    run: &'a CrewRealityRun,
    branch: &str,
) -> &'a orbyn_contracts::CrewRealityCandidate {
    run.candidates
        .iter()
        .find(|candidate| candidate.worktree_branch == branch)
        .unwrap()
}

pub(super) fn comparison_candidates(fixture: &Fixture) -> Vec<ComparisonCandidate> {
    let a = reality_candidate(&fixture.run, "reality/candidate-a");
    let b = reality_candidate(&fixture.run, "reality/candidate-b");
    let path = "web/src/features/pulls/detail/PullDetail.tsx".to_owned();
    // Comparison ids are lexicographic so the selected pair is A then B; the Reality ids are
    // mapped explicitly, exactly as the runner contract requires.
    vec![
        ComparisonCandidate {
            id: "candidate-a".into(),
            label: a.label.clone(),
            paths: vec![path.clone()],
            behaviors: vec!["reviews.identity".into()],
            revision: Some(fixture.a.clone()),
        },
        ComparisonCandidate {
            id: "candidate-b".into(),
            label: b.label.clone(),
            paths: vec![path],
            behaviors: vec!["reviews.identity".into()],
            revision: Some(fixture.b.clone()),
        },
    ]
}

pub(super) fn candidate_map(fixture: &Fixture) -> Vec<RealityCandidateMap> {
    let a = reality_candidate(&fixture.run, "reality/candidate-a");
    let b = reality_candidate(&fixture.run, "reality/candidate-b");
    vec![
        RealityCandidateMap {
            comparison_candidate_id: "candidate-a".into(),
            reality_candidate_id: a.id.clone(),
        },
        RealityCandidateMap {
            comparison_candidate_id: "candidate-b".into(),
            reality_candidate_id: b.id.clone(),
        },
    ]
}

pub(super) fn passing_profile() -> GateProfile {
    let command = |args: &[&str]| GateCommand {
        program: "git".into(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        cwd: None,
        timeout_secs: 30,
    };
    GateProfile {
        unmetered: true,
        tests: command(&["status", "--porcelain"]),
        migration: command(&["rev-parse", "HEAD"]),
        // `{tree}` is a gate placeholder, so a literal `HEAD^{tree}` would be rendered; this
        // controlled profile uses a real clean-working-tree check instead.
        security: command(&["diff", "--exit-code"]),
        offline: None,
        accessibility: None,
        metrics: None,
    }
}

pub(super) async fn run_comparison(fixture: &Fixture, mode: Mode) -> CounterexampleComparisonView {
    run_comparison_with_trees(fixture, mode, real_trees(fixture)).await
}

pub(super) async fn run_comparison_with_trees(
    fixture: &Fixture,
    mode: Mode,
    trees: RealTrees,
) -> CounterexampleComparisonView {
    let runner = VariantRunner::new(mode).with_real_trees(trees);
    fixture
        .core
        .set_counterexample_runner_for_test(Some(runner));
    let mut body = start_body(&fixture.scenario);
    body.candidates = comparison_candidates(fixture);
    let started = fixture
        .core
        .crew_counterexample_compare_start(&fixture.project, body)
        .await
        .unwrap();
    wait_comparison(&fixture.core, &fixture.project, &started.comparison.id).await
}

pub(super) async fn bound_fixture(
    criteria: RealityEvaluationCriteria,
    budget: u32,
) -> (Fixture, CounterexampleComparisonView) {
    let fixture = build_fixture(criteria, budget, true);
    let view = run_comparison(&fixture, Mode::TwoValidFixes).await;
    assert_eq!(
        view.comparison.state,
        ComparisonState::AwaitingDecision,
        "comparison error: {:?}; versions: {:?}",
        view.comparison.error,
        view.comparison
            .versions
            .iter()
            .map(|version| (&version.variant, &version.status, &version.reason))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        view.comparison.classification,
        Some(ComparisonClassification::Clean)
    );
    (fixture, view)
}

pub(super) async fn bind(
    fixture: &Fixture,
    view: &CounterexampleComparisonView,
) -> orbyn_store::RealityComparisonBinding {
    fixture
        .core
        .crew_counterexample_bind_reality(
            &fixture.project,
            &fixture.run.id,
            &view.comparison.id,
            candidate_map(fixture),
        )
        .await
        .unwrap()
}

pub(super) async fn import_ready(
    fixture: &Fixture,
    view: &CounterexampleComparisonView,
) -> orbyn_store::RealityComparisonBinding {
    let _ = bind(fixture, view).await;
    let receipts = fixture
        .core
        .crew_counterexample_verify_gates(&fixture.project, &view.comparison.id, &passing_profile())
        .await
        .unwrap();
    assert!(
        receipts
            .iter()
            .all(|receipt| receipt.tests && receipt.migration && receipt.security),
        "gate receipts: {receipts:?}"
    );
    fixture
        .core
        .crew_counterexample_prepare_reality_import(&fixture.project, &view.comparison.id)
        .await
        .unwrap()
}

pub(super) fn reality_audits(fixture: &Fixture, action: &str) -> usize {
    fixture
        .core
        .store
        .list_audit(None, 1000)
        .unwrap()
        .into_iter()
        .filter(|event| event.target == fixture.project && event.action == action)
        .count()
}

pub(super) fn assert_no_candidate_evaluations(fixture: &Fixture) {
    assert_eq!(
        reality_audits(fixture, "crew.reality.candidate_evaluated"),
        0
    );
    let run = fixture
        .core
        .store
        .get_reality_run(&fixture.project, &fixture.run.id)
        .unwrap();
    assert_eq!(run.status, RealityRunStatus::Proposed);
    assert!(
        run.candidates
            .iter()
            .all(|candidate| candidate.status == orbyn_contracts::RealityCandidateStatus::Queued)
    );
}

#[tokio::test]
async fn a_real_git_bound_comparison_imports_through_the_trusted_source() {
    let (fixture, view) = bound_fixture(RealityEvaluationCriteria::default(), 900).await;
    let binding = import_ready(&fixture, &view).await;
    assert_eq!(binding.state, orbyn_store::RealityBindingState::Ready);
    assert_eq!(binding.identity.merge_order, "a_then_b");
    // The controlled fixture makes the combined commit itself the A-then-B merge; a later
    // resolution commit is allowed and recorded in the real demo.
    assert_eq!(
        binding.identity.merge_commit,
        binding.identity.combined_commit
    );
    let run = fixture
        .core
        .import_counterexample_measurements(&fixture.project, &fixture.run.id, &view.comparison.id)
        .await
        .unwrap();
    assert_eq!(run.status, RealityRunStatus::Compared);
    assert_eq!(run.candidates.len(), 2);
    assert!(run.candidates.iter().all(|candidate| candidate.status
        == orbyn_contracts::RealityCandidateStatus::Passed
        && candidate.functional_passed
        && candidate.existing_tests_passed
        && candidate.migration_compatible
        && candidate.security_passed));
    assert!(run.candidates.iter().all(|candidate| {
        candidate
            .evidence_uri
            .as_deref()
            .is_some_and(|uri| uri.starts_with("orbyn://counterexample/comparison/"))
    }));
    // Both candidates pass every hard gate and there is no numeric metric; deterministic tie.
    assert_eq!(run.winning_candidate_id, None);
    assert!(run.trade_off_summary.contains("no automatic winner"));
    assert_eq!(
        reality_audits(&fixture, "crew.reality.candidate_evaluated"),
        2
    );
    // Exactly one audit trail for binding, gates and readiness.
    assert_eq!(
        reality_audits(&fixture, "crew.counterexamples.reality.bind"),
        1
    );
    assert_eq!(
        reality_audits(&fixture, "crew.counterexamples.reality.gates"),
        2
    );
    assert_eq!(
        reality_audits(&fixture, "crew.counterexamples.reality.ready"),
        1
    );
    // No merge or ref change: candidate branches still hold their commits and main is the base.
    assert_eq!(
        git(
            &fixture.repo,
            &["rev-parse", "refs/heads/reality/candidate-a"]
        ),
        fixture.a
    );
    assert_eq!(
        git(
            &fixture.repo,
            &["rev-parse", "refs/heads/reality/candidate-b"]
        ),
        fixture.b
    );
    assert_eq!(
        git(&fixture.repo, &["rev-parse", "refs/heads/main"]),
        fixture.base
    );
}
