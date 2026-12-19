//! Real end-to-end proof: four built variant trees through the real browser runner, real
//! independent gate commands, and the Core-owned `MeasurementSource` into Reality.
//!
//! Opt-in only: requires four prepared clean variant worktrees with built UIs and the
//! `--variants` map (see `web/e2e/counterexamples/runner/README.md`), a project checkout at the
//! base commit with branches `reality/candidate-a`/`reality/candidate-b`, Node, Playwright's
//! headless shell, and the gate tools on the host (override with ORBYN_COUNTEREXAMPLES_NODE/GIT/PYTHON).
//! Run with `--ignored` on the box:
//! `ORBYN_COUNTEREXAMPLES_REAL_E2E=1 ORBYN_COUNTEREXAMPLES_VARIANTS=... \
//!  ORBYN_COUNTEREXAMPLES_REAL_PROJECT=... cargo test -p orbyn-core --lib \
//!  crew::counterexamples::comparison::tests::reality_e2e -- --ignored --nocapture`.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::reality::*;
use super::*;
use crate::crew::counterexamples::reality::{GateCommand, GateProfile, RealityCandidateMap};
use crate::crew::counterexamples::runner::CounterexampleRunnerConfig;
use orbyn_contracts::{
    ComparisonCandidate, ComparisonState, RealityCandidateSpec, RealityEvaluationCriteria,
    RealityRunStatus, StartRealityRunRequest,
};

fn env_path(name: &str) -> Result<PathBuf, String> {
    std::env::var(name)
        .map(PathBuf::from)
        .map_err(|_| format!("{name} is required for the real Counterexamples Reality spec"))
}

fn tool(name: &str, fallback: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

fn variant_commit(variants: &serde_json::Value, slot: &str, field: &str) -> Result<String, String> {
    variants
        .get(slot)
        .and_then(|value| value.get(field))
        .and_then(|value| value.as_str())
        .map(str::to_owned)
        .ok_or_else(|| format!("variants.{slot}.{field} is missing"))
}

#[tokio::test]
#[ignore = "real browser runner and four built trees; requires ORBYN_COUNTEREXAMPLES_REAL_E2E=1"]
async fn real_four_tree_comparison_imports_through_the_trusted_source() {
    if std::env::var("ORBYN_COUNTEREXAMPLES_REAL_E2E").as_deref() != Ok("1") {
        eprintln!(
            "skipping the real Counterexamples Reality spec: ORBYN_COUNTEREXAMPLES_REAL_E2E != 1"
        );
        return;
    }
    let variants_path = env_path("ORBYN_COUNTEREXAMPLES_VARIANTS").unwrap();
    let project_path = env_path("ORBYN_COUNTEREXAMPLES_REAL_PROJECT").unwrap();
    let variants: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&variants_path).unwrap()).unwrap();
    let node = tool("ORBYN_COUNTEREXAMPLES_NODE", "node");
    let git_tool = tool("ORBYN_COUNTEREXAMPLES_GIT", "git");
    let python = tool("ORBYN_COUNTEREXAMPLES_PYTHON", "python3");
    let base_commit = variant_commit(&variants, "base", "commit").unwrap();
    let a_commit = variant_commit(&variants, "a", "commit").unwrap();
    let b_commit = variant_commit(&variants, "b", "commit").unwrap();
    let combined_commit = variant_commit(&variants, "combined", "commit").unwrap();
    let a_workspace = canonical(Path::new(&variant_commit(&variants, "a", "root").unwrap()));
    let b_workspace = canonical(Path::new(&variant_commit(&variants, "b", "root").unwrap()));
    let branch_a = std::env::var("ORBYN_COUNTEREXAMPLES_REAL_BRANCH_A")
        .unwrap_or_else(|_| "reality/candidate-a".into());
    let branch_b = std::env::var("ORBYN_COUNTEREXAMPLES_REAL_BRANCH_B")
        .unwrap_or_else(|_| "reality/candidate-b".into());
    assert_eq!(
        git(&project_path, &["rev-parse", "HEAD"]),
        base_commit,
        "the project checkout must be at the frozen base commit"
    );
    assert_eq!(
        git(
            &project_path,
            &["rev-parse", &format!("refs/heads/{branch_a}")]
        ),
        a_commit,
        "{branch_a} must point at the A variant commit"
    );
    assert_eq!(
        git(
            &project_path,
            &["rev-parse", &format!("refs/heads/{branch_b}")]
        ),
        b_commit,
        "{branch_b} must point at the B variant commit"
    );
    let tooling = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let web = tooling.join("web");
    let runner = web.join("e2e/counterexamples/runner/runner.mjs");
    assert!(
        runner.is_file(),
        "the browser runner is missing at {}",
        runner.display()
    );
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    config.counterexamples_runner = Some(CounterexampleRunnerConfig {
        program: node.clone(),
        args: vec![
            runner.to_string_lossy().into_owned(),
            "--variants".into(),
            variants_path.to_string_lossy().into_owned(),
        ],
        cwd: Some(web.clone()),
        digest: None,
    });
    let core = Arc::new(Core::open(config).unwrap());
    let project = fixtures::project(&core, &project_path.to_string_lossy(), "Reality E2E", true);
    core.store.trust_project(&project.id, "person").unwrap();
    let scenario = create(&core, &project.id);
    assert_eq!(
        scenario.fixture_digest,
        "18374e65d693c93ddc12b80305a3aeaaa7b76b80e1fb0949a0cb9a169f201bb6"
    );
    let run = core
        .create_reality_run(
            &project.id,
            StartRealityRunRequest {
                title: "Compare two review-loading fixes".into(),
                requirement: "Keep the selected pull request identity while loading".into(),
                base_revision: base_commit.clone(),
                fixture_digest: scenario.fixture_digest.clone(),
                criteria: RealityEvaluationCriteria::default(),
                time_budget_secs: 900,
                spend_budget_cents: 0,
                candidates: vec![
                    RealityCandidateSpec {
                        label: "A blank while loading".into(),
                        worktree_branch: branch_a.clone(),
                        worktree_path: Some(a_workspace.clone()),
                    },
                    RealityCandidateSpec {
                        label: "B keep the previous review labelled".into(),
                        worktree_branch: branch_b.clone(),
                        worktree_path: Some(b_workspace.clone()),
                    },
                ],
            },
            "person",
        )
        .unwrap();
    let a_reality = reality_candidate(&run, &branch_a);
    let b_reality = reality_candidate(&run, &branch_b);
    let path = "web/src/features/pulls/detail/PullDetail.tsx".to_owned();
    let mut body = start_body(&scenario);
    body.candidates = vec![
        ComparisonCandidate {
            id: "candidate-a".into(),
            label: a_reality.label.clone(),
            paths: vec![path.clone()],
            behaviors: vec!["reviews.identity".into()],
            revision: Some(a_commit.clone()),
        },
        ComparisonCandidate {
            id: "candidate-b".into(),
            label: b_reality.label.clone(),
            paths: vec![path],
            behaviors: vec!["reviews.identity".into()],
            revision: Some(b_commit.clone()),
        },
    ];
    let started = core
        .crew_counterexample_compare_start(&project.id, body)
        .await
        .unwrap();
    let timeout_secs = std::env::var("ORBYN_COUNTEREXAMPLES_REAL_TIMEOUT_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(480);
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let view = loop {
        let view = core
            .crew_counterexample_comparison(&project.id, &started.comparison.id)
            .await
            .unwrap();
        if view.comparison.state != ComparisonState::Running {
            break view;
        }
        assert!(
            Instant::now() < deadline,
            "the real comparison did not finish within {timeout_secs}s"
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
    };
    let comparison = &view.comparison;
    assert_eq!(
        comparison.state,
        ComparisonState::AwaitingDecision,
        "real comparison ended in {:?}: {:?}",
        comparison.state,
        comparison.error
    );
    assert_eq!(
        comparison.classification,
        Some(ComparisonClassification::Clean)
    );
    assert!(comparison.elapsed_ms > 0);
    let observed: Vec<_> = comparison
        .versions
        .iter()
        .map(|version| {
            let tree = version.observed_tree.as_ref().expect("an observed tree");
            (
                version.variant,
                tree.commit.clone(),
                tree.tree.clone(),
                tree.workspace.clone(),
                version.status,
            )
        })
        .collect();
    assert_eq!(
        observed
            .iter()
            .map(|entry| entry.1.as_str())
            .collect::<Vec<_>>(),
        vec![
            base_commit.as_str(),
            a_commit.as_str(),
            b_commit.as_str(),
            combined_commit.as_str(),
        ]
        .into_iter()
        .collect::<Vec<_>>()
    );
    assert!(
        observed
            .iter()
            .all(|entry| entry.4 == ComparisonVersionStatus::Pass)
    );
    assert_eq!(
        observed
            .iter()
            .map(|entry| entry.2.as_str())
            .collect::<std::collections::HashSet<_>>()
            .len(),
        4
    );
    assert_eq!(
        observed
            .iter()
            .map(|entry| entry.3.as_str())
            .collect::<std::collections::HashSet<_>>()
            .len(),
        4
    );
    let mapping = vec![
        RealityCandidateMap {
            comparison_candidate_id: "candidate-a".into(),
            reality_candidate_id: a_reality.id.clone(),
        },
        RealityCandidateMap {
            comparison_candidate_id: "candidate-b".into(),
            reality_candidate_id: b_reality.id.clone(),
        },
    ];
    let binding = core
        .crew_counterexample_bind_reality(&project.id, &run.id, &comparison.id, mapping)
        .await
        .unwrap();
    assert_eq!(binding.identity.merge_order, "a_then_b");
    assert_eq!(binding.identity.base_commit, base_commit);
    // The recorded merge commit is the real A-then-B merge; the combined commit is the
    // resolution commit on top of it, so the two identities differ and the order is asserted.
    assert_ne!(
        binding.identity.merge_commit,
        binding.identity.combined_commit
    );
    let merge_row = git(
        &project_path,
        &[
            "rev-list",
            "--parents",
            "-n",
            "1",
            &binding.identity.merge_commit,
        ],
    );
    let mut parts = merge_row.split_whitespace();
    assert_eq!(parts.next(), Some(binding.identity.merge_commit.as_str()));
    assert_eq!(parts.next(), Some(a_commit.as_str()));
    assert_eq!(parts.next(), Some(b_commit.as_str()));
    assert_eq!(
        git(&project_path, &["rev-parse", "refs/heads/main"]),
        base_commit
    );
    // Independent gates: real tests in each candidate worktree, real migration-path diff, real
    // security diff scan. These are separate commands, not browser observations.
    let gate_command =
        |program: &str, args: &[&str], cwd: Option<&str>, timeout_secs: u64| GateCommand {
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd: cwd.map(str::to_owned),
            timeout_secs,
        };
    let security_script = tooling.join("scripts/counterexamples/security_gate.py");
    let profile = GateProfile {
        unmetered: true,
        tests: gate_command(
            &node,
            &[
                "node_modules/vitest/vitest.mjs",
                "run",
                "src/features/crew/counterexamples",
            ],
            Some("web"),
            180,
        ),
        migration: gate_command(
            &git_tool,
            &[
                "diff",
                "--exit-code",
                "{base}",
                "{commit}",
                "--",
                "crates/orbyn-store/src/migrations.rs",
                "crates/orbyn-store/src/sql",
            ],
            None,
            60,
        ),
        security: gate_command(
            &python,
            &[&security_script.to_string_lossy(), "{base}", "{commit}"],
            None,
            60,
        ),
        offline: None,
        accessibility: None,
        metrics: None,
    };
    let receipts = core
        .crew_counterexample_verify_gates(&project.id, &comparison.id, &profile)
        .await
        .unwrap();
    assert_eq!(receipts.len(), 2);
    for receipt in &receipts {
        assert!(receipt.tests, "real candidate tests gate failed");
        assert!(receipt.migration, "real migration gate failed");
        assert!(receipt.security, "real security gate failed");
        assert_eq!(receipt.commands.len(), 3);
    }
    let ready = core
        .crew_counterexample_prepare_reality_import(&project.id, &comparison.id)
        .await
        .unwrap();
    assert_eq!(ready.state, orbyn_store::RealityBindingState::Ready);
    let imported = core
        .import_counterexample_measurements(&project.id, &run.id, &comparison.id)
        .await
        .unwrap();
    assert_eq!(imported.status, RealityRunStatus::Compared);
    assert!(imported.candidates.iter().all(|candidate| candidate.status
        == orbyn_contracts::RealityCandidateStatus::Passed
        && candidate.functional_passed
        && candidate.existing_tests_passed
        && candidate.migration_compatible
        && candidate.security_passed));
    assert_eq!(
        imported.winning_candidate_id, None,
        "all hard gates pass; no numeric metric separates the candidates"
    );
    assert_eq!(
        git(
            &project_path,
            &["rev-parse", &format!("refs/heads/{branch_a}")]
        ),
        a_commit
    );
    assert_eq!(
        git(
            &project_path,
            &["rev-parse", &format!("refs/heads/{branch_b}")]
        ),
        b_commit
    );
    // Evidence record for the implementation record.
    let evidence_dir = std::env::var("ORBYN_COUNTEREXAMPLES_REAL_EVIDENCE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| tooling.join("web/test-results/counterexamples-reality"));
    std::fs::create_dir_all(&evidence_dir).unwrap();
    let evidence_path = evidence_dir.join("e2e.json");
    let evidence = serde_json::json!({
        "capturedAt": crate::util::now(),
        "testedCommit": std::env::var("ORBYN_COUNTEREXAMPLES_REAL_HEAD").ok(),
        "variants": variants,
        "comparisonId": comparison.id,
        "comparisonDigest": comparison.digest,
        "elapsedMs": comparison.elapsed_ms,
        "classification": comparison.classification,
        "observed": observed.iter().map(|entry| serde_json::json!({
            "variant": entry.0,
            "commit": entry.1,
            "tree": entry.2,
            "workspace": entry.3,
            "status": entry.4,
        })).collect::<Vec<_>>(),
        "binding": ready,
        "gateReceipts": receipts,
        "run": imported,
    });
    std::fs::write(
        &evidence_path,
        serde_json::to_string_pretty(&evidence).unwrap(),
    )
    .unwrap();
    println!(
        "REAL_REALITY_E2E_OK comparison={} elapsed_ms={} evidence={}",
        comparison.id,
        comparison.elapsed_ms,
        evidence_path.display()
    );
}
