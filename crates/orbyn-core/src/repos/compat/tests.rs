#[path = "tests_guards.rs"]
mod guards;
#[path = "tests_lifecycle.rs"]
mod lifecycle;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    AddRepoFolder, CompatCheckSpec, CompatOrder, CompatPairKind, CompatPairOutcome,
    CreateCompatMatrix, WorkspaceSetup,
};

use crate::CoreConfig;
use crate::app::Core;
use crate::testing::{TempDir, library, run_git};

fn node_program() -> String {
    for candidate in ["node", "node.exe"] {
        if std::process::Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return candidate.to_owned();
        }
    }
    panic!("node executable is required for cross-repo compatibility tests");
}

fn init_git_repo(path: &Path) -> PathBuf {
    std::fs::create_dir_all(path).unwrap();
    run_git(path, &["init", "-q", "-b", "main"]);
    run_git(path, &["config", "user.email", "compat-test@example.com"]);
    run_git(path, &["config", "user.name", "Compat Test"]);
    run_git(path, &["config", "core.autocrlf", "false"]);
    crate::util::canonicalize(path).unwrap()
}

fn commit_file(repo: &Path, name: &str, content: &str, msg: &str) -> String {
    std::fs::write(repo.join(name), content).unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-q", "-m", msg]);
    git_head(repo)
}

fn git_head(repo: &Path) -> String {
    let out = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn git_branch(repo: &Path) -> String {
    let out = std::process::Command::new("git")
        .args(["branch", "--show-current"])
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

async fn open_core(dir: &TempDir, multi_repo: bool, repo_compat: bool) -> Arc<Core> {
    let root = library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.multi_repo = multi_repo;
    config.repo_compatibility = repo_compat;
    let core = Arc::new(Core::open(config).unwrap());
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    core
}

async fn setup_two_repos(core: &Core, svc_dir: &Path, cli_dir: &Path) -> (String, String) {
    let project = core.add_project(&svc_dir.to_string_lossy()).await.unwrap();
    core.trust_project(&project.id, "user").unwrap();
    let cli = core
        .add_repo_folder(
            &project.id,
            AddRepoFolder {
                path: cli_dir.to_string_lossy().into_owned(),
            },
        )
        .await
        .unwrap();
    core.trust_repo(&project.id, &cli.id).await.unwrap();
    (project.id, cli.id)
}

async fn run_and_wait(
    core: &Arc<Core>,
    project_id: &str,
    matrix_id: &str,
) -> orbyn_contracts::CompatMatrix {
    let _started = core.run_compat_matrix(project_id, matrix_id).await.unwrap();
    let mut ticker = tokio::time::interval(Duration::from_millis(25));
    for _ in 0..600 {
        ticker.tick().await;
        let matrix = core.get_compat_matrix(project_id, matrix_id).unwrap();
        let active = matrix.pairs.iter().any(|p| {
            matches!(
                p.outcome,
                CompatPairOutcome::Pending | CompatPairOutcome::Running
            )
        });
        if !active {
            return matrix;
        }
    }
    panic!("compatibility matrix run did not finish in time");
}

fn write_contract_harness(dir: &Path) -> PathBuf {
    let script = dir.join("verify_contract.mjs");
    std::fs::write(
        &script,
        r#"
import { readFileSync } from "node:fs";
import path from "node:path";

const svcDir = process.env.ORBYN_COMPAT_SERVICE_DIR;
const cliDir = process.env.ORBYN_COMPAT_CLIENT_DIR;
const pair = process.env.ORBYN_COMPAT_PAIR;
if (!svcDir || !cliDir) {
  console.error("missing compat env vars");
  process.exit(2);
}
const svc = JSON.parse(readFileSync(path.join(svcDir, "contract.json"), "utf8"));
const cli = JSON.parse(readFileSync(path.join(cliDir, "contract.json"), "utf8"));
const ok = cli.supported_protocols.some((p) => svc.accepted_protocols.includes(p));
console.log(`pair=${pair} svc=${JSON.stringify(svc.accepted_protocols)} cli=${JSON.stringify(cli.supported_protocols)} ok=${ok}`);
if (!ok) {
  console.error(`incompatible protocols for ${pair}`);
  process.exit(1);
}
"#,
    )
    .unwrap();
    script
}

fn pair_outcome(matrix: &orbyn_contracts::CompatMatrix, kind: CompatPairKind) -> CompatPairOutcome {
    matrix
        .pairs
        .iter()
        .find(|p| p.pair == kind)
        .unwrap()
        .outcome
}

fn assert_no_compat_worktrees(core: &Core) {
    let compat_dir = core.config.data_dir.join("compat");
    if compat_dir.exists() {
        let entries: Vec<_> = std::fs::read_dir(&compat_dir).unwrap().collect();
        assert!(
            entries.is_empty(),
            "expected zero leaked compat directories, found {entries:?}"
        );
    }
}

#[tokio::test]
async fn client_first_and_service_first_and_blocked_matrices_leave_source_repos_untouched() {
    let dir = TempDir::new();
    let core = open_core(&dir, true, true).await;
    let harness = write_contract_harness(dir.path());
    let node = node_program();

    let svc = init_git_repo(&dir.path().join("service-repo"));
    let cli = init_git_repo(&dir.path().join("client-repo"));

    // Independent per-repo files + commits on `main` (current) and `candidate` branches.
    let svc_cur = commit_file(
        &svc,
        "contract.json",
        r#"{"accepted_protocols":[1]}"#,
        "svc v1 only",
    );
    run_git(&svc, &["checkout", "-q", "-b", "candidate"]);
    let svc_cand_drop_v1 = commit_file(
        &svc,
        "contract.json",
        r#"{"accepted_protocols":[2]}"#,
        "svc v2 only (drops v1)",
    );
    run_git(&svc, &["checkout", "-q", "main"]);

    let cli_cur = commit_file(
        &cli,
        "contract.json",
        r#"{"supported_protocols":[1]}"#,
        "cli v1 only",
    );
    run_git(&cli, &["checkout", "-q", "-b", "candidate"]);
    let cli_cand_dual = commit_file(
        &cli,
        "contract.json",
        r#"{"supported_protocols":[2,1]}"#,
        "cli supports v2 and falls back to v1",
    );
    run_git(&cli, &["checkout", "-q", "main"]);

    // Leave uncommitted dirty files in both original repos to verify complete isolation.
    std::fs::write(svc.join("dirty.txt"), "keep-service-dirty\n").unwrap();
    std::fs::write(cli.join("dirty.txt"), "keep-client-dirty\n").unwrap();

    let (project_id, cli_id) = setup_two_repos(&core, &svc, &cli).await;

    // 1. Client-first fixture: CC=Pass, CandCur=ContractFail, CurCand=Pass, SS=Pass.
    let m1 = core
        .create_compat_matrix(
            &project_id,
            CreateCompatMatrix {
                service_repo_id: project_id.clone(),
                client_repo_id: cli_id.clone(),
                service_current_ref: "main".into(),
                service_candidate_ref: "candidate".into(),
                client_current_ref: "main".into(),
                client_candidate_ref: "candidate".into(),
                check: CompatCheckSpec {
                    name: "Protocol v1->v2".into(),
                    command: vec![node.clone(), harness.to_string_lossy().into_owned()],
                    timeout_secs: 30,
                    stateful_changes: false,
                },
            },
        )
        .await
        .unwrap();
    assert_eq!(m1.service_current_sha, svc_cur);
    assert_eq!(m1.service_candidate_sha, svc_cand_drop_v1);
    assert_eq!(m1.client_current_sha, cli_cur);
    assert_eq!(m1.client_candidate_sha, cli_cand_dual);
    assert_eq!(m1.recommendation.rollout_order, CompatOrder::Unknown);

    let done1 = run_and_wait(&core, &project_id, &m1.id).await;
    assert_eq!(
        pair_outcome(&done1, CompatPairKind::CurrentCurrent),
        CompatPairOutcome::Pass
    );
    assert_eq!(
        pair_outcome(&done1, CompatPairKind::CurrentCandidate),
        CompatPairOutcome::Pass
    );
    assert_eq!(
        pair_outcome(&done1, CompatPairKind::CandidateCurrent),
        CompatPairOutcome::ContractFail
    );
    assert_eq!(
        pair_outcome(&done1, CompatPairKind::CandidateCandidate),
        CompatPairOutcome::Pass
    );
    assert_eq!(done1.recommendation.rollout_order, CompatOrder::ClientFirst);
    assert_eq!(
        done1.recommendation.rollback_order,
        CompatOrder::ServiceFirst
    );
    assert!(done1.recommendation.stateful_caveat.contains("stateful"));
    assert_no_compat_worktrees(&core);

    // Original repos' branches, HEADs, and dirty files remain 100% untouched.
    assert_eq!(git_branch(&svc), "main");
    assert_eq!(git_branch(&cli), "main");
    assert_eq!(git_head(&svc), svc_cur);
    assert_eq!(git_head(&cli), cli_cur);
    assert_eq!(
        std::fs::read_to_string(svc.join("dirty.txt")).unwrap(),
        "keep-service-dirty\n"
    );
    assert_eq!(
        std::fs::read_to_string(cli.join("dirty.txt")).unwrap(),
        "keep-client-dirty\n"
    );

    // 2. Service-first fixture: svc@candidate supports [1, 2], cli@candidate requires [2].
    run_git(&svc, &["checkout", "-q", "candidate"]);
    let _svc_cand_dual = commit_file(
        &svc,
        "contract.json",
        r#"{"accepted_protocols":[1,2]}"#,
        "svc dual v1+v2",
    );
    run_git(&svc, &["checkout", "-q", "main"]);
    run_git(&cli, &["checkout", "-q", "candidate"]);
    let _cli_cand_v2 = commit_file(
        &cli,
        "contract.json",
        r#"{"supported_protocols":[2]}"#,
        "cli v2 only",
    );
    run_git(&cli, &["checkout", "-q", "main"]);

    let m2 = core
        .create_compat_matrix(
            &project_id,
            CreateCompatMatrix {
                service_repo_id: project_id.clone(),
                client_repo_id: cli_id.clone(),
                service_current_ref: "main".into(),
                service_candidate_ref: "candidate".into(),
                client_current_ref: "main".into(),
                client_candidate_ref: "candidate".into(),
                check: CompatCheckSpec {
                    name: "Service first".into(),
                    command: vec![node.clone(), harness.to_string_lossy().into_owned()],
                    timeout_secs: 30,
                    stateful_changes: false,
                },
            },
        )
        .await
        .unwrap();
    let done2 = run_and_wait(&core, &project_id, &m2.id).await;
    assert_eq!(
        pair_outcome(&done2, CompatPairKind::CurrentCurrent),
        CompatPairOutcome::Pass
    );
    assert_eq!(
        pair_outcome(&done2, CompatPairKind::CurrentCandidate),
        CompatPairOutcome::ContractFail
    );
    assert_eq!(
        pair_outcome(&done2, CompatPairKind::CandidateCurrent),
        CompatPairOutcome::Pass
    );
    assert_eq!(
        pair_outcome(&done2, CompatPairKind::CandidateCandidate),
        CompatPairOutcome::Pass
    );
    assert_eq!(
        done2.recommendation.rollout_order,
        CompatOrder::ServiceFirst
    );
    assert_eq!(
        done2.recommendation.rollback_order,
        CompatOrder::ClientFirst
    );

    // 3. Blocked fixture: svc@candidate v2 only, cli@candidate v2 only.
    let m3 = core
        .create_compat_matrix(
            &project_id,
            CreateCompatMatrix {
                service_repo_id: project_id.clone(),
                client_repo_id: cli_id,
                service_current_ref: "main".into(),
                service_candidate_ref: svc_cand_drop_v1,
                client_current_ref: "main".into(),
                client_candidate_ref: "candidate".into(),
                check: CompatCheckSpec {
                    name: "Blocked break".into(),
                    command: vec![node, harness.to_string_lossy().into_owned()],
                    timeout_secs: 30,
                    stateful_changes: false,
                },
            },
        )
        .await
        .unwrap();
    let done3 = run_and_wait(&core, &project_id, &m3.id).await;
    assert_eq!(
        pair_outcome(&done3, CompatPairKind::CurrentCurrent),
        CompatPairOutcome::Pass
    );
    assert_eq!(
        pair_outcome(&done3, CompatPairKind::CurrentCandidate),
        CompatPairOutcome::ContractFail
    );
    assert_eq!(
        pair_outcome(&done3, CompatPairKind::CandidateCurrent),
        CompatPairOutcome::ContractFail
    );
    assert_eq!(
        pair_outcome(&done3, CompatPairKind::CandidateCandidate),
        CompatPairOutcome::Pass
    );
    assert_eq!(done3.recommendation.rollout_order, CompatOrder::Blocked);
    assert_eq!(done3.recommendation.rollback_order, CompatOrder::Blocked);
    assert_no_compat_worktrees(&core);
}

#[tokio::test]
async fn timeout_missing_tool_cancelled_and_redaction_leave_zero_leaked_worktrees() {
    let dir = TempDir::new();
    let core = open_core(&dir, true, true).await;
    let node = node_program();

    let svc = init_git_repo(&dir.path().join("svc"));
    let cli = init_git_repo(&dir.path().join("cli"));
    commit_file(&svc, "a.txt", "1\n", "init svc");
    commit_file(&cli, "b.txt", "1\n", "init cli");
    let (project_id, cli_id) = setup_two_repos(&core, &svc, &cli).await;

    // Missing tool -> MissingTool
    let missing = core
        .create_compat_matrix(
            &project_id,
            CreateCompatMatrix {
                service_repo_id: project_id.clone(),
                client_repo_id: cli_id.clone(),
                service_current_ref: "main".into(),
                service_candidate_ref: "main".into(),
                client_current_ref: "main".into(),
                client_candidate_ref: "main".into(),
                check: CompatCheckSpec {
                    name: "Missing binary".into(),
                    command: vec!["orbyn-missing-compat-binary-6090".into()],
                    timeout_secs: 5,
                    stateful_changes: false,
                },
            },
        )
        .await
        .unwrap();
    let missing_done = run_and_wait(&core, &project_id, &missing.id).await;
    assert_eq!(
        pair_outcome(&missing_done, CompatPairKind::CurrentCurrent),
        CompatPairOutcome::MissingTool
    );
    assert_eq!(
        missing_done.recommendation.rollout_order,
        CompatOrder::Unknown
    );
    assert_no_compat_worktrees(&core);

    // Timeout -> Timeout
    let timeout_m = core
        .create_compat_matrix(
            &project_id,
            CreateCompatMatrix {
                service_repo_id: project_id.clone(),
                client_repo_id: cli_id.clone(),
                service_current_ref: "main".into(),
                service_candidate_ref: "main".into(),
                client_current_ref: "main".into(),
                client_candidate_ref: "main".into(),
                check: CompatCheckSpec {
                    name: "Timeout".into(),
                    command: vec![
                        node.clone(),
                        "-e".into(),
                        "setTimeout(() => {}, 10000)".into(),
                    ],
                    timeout_secs: 1,
                    stateful_changes: false,
                },
            },
        )
        .await
        .unwrap();
    let timeout_done = run_and_wait(&core, &project_id, &timeout_m.id).await;
    assert_eq!(
        pair_outcome(&timeout_done, CompatPairKind::CurrentCurrent),
        CompatPairOutcome::Timeout
    );
    assert_no_compat_worktrees(&core);

    // Cancel active run -> Cancelled + zero leaked worktrees
    let slow_m = core
        .create_compat_matrix(
            &project_id,
            CreateCompatMatrix {
                service_repo_id: project_id.clone(),
                client_repo_id: cli_id.clone(),
                service_current_ref: "main".into(),
                service_candidate_ref: "main".into(),
                client_current_ref: "main".into(),
                client_candidate_ref: "main".into(),
                check: CompatCheckSpec {
                    name: "Slow cancel".into(),
                    command: vec![
                        node.clone(),
                        "-e".into(),
                        "setTimeout(() => {}, 20000)".into(),
                    ],
                    timeout_secs: 30,
                    stateful_changes: false,
                },
            },
        )
        .await
        .unwrap();
    let started = core
        .run_compat_matrix(&project_id, &slow_m.id)
        .await
        .unwrap();
    assert!(
        started
            .pairs
            .iter()
            .any(|p| p.outcome == CompatPairOutcome::Running)
    );
    tokio::task::yield_now().await;
    let cancelled = core
        .cancel_compat_matrix(&project_id, &slow_m.id)
        .await
        .unwrap();
    assert!(
        cancelled
            .pairs
            .iter()
            .all(|p| p.outcome == CompatPairOutcome::Cancelled)
    );
    assert_no_compat_worktrees(&core);

    // Secret redaction in evidence
    let secret_m = core
        .create_compat_matrix(
            &project_id,
            CreateCompatMatrix {
                service_repo_id: project_id.clone(),
                client_repo_id: cli_id,
                service_current_ref: "main".into(),
                service_candidate_ref: "main".into(),
                client_current_ref: "main".into(),
                client_candidate_ref: "main".into(),
                check: CompatCheckSpec {
                    name: "Redact check".into(),
                    command: vec![
                        node,
                        "-e".into(),
                        "console.log('token=sk-1234567890abcdef1234567890abcdef')".into(),
                    ],
                    timeout_secs: 10,
                    stateful_changes: false,
                },
            },
        )
        .await
        .unwrap();
    let secret_done = run_and_wait(&core, &project_id, &secret_m.id).await;
    let ev = secret_done.pairs[0].evidence.as_deref().unwrap();
    assert!(!ev.contains("sk-1234567890abcdef1234567890abcdef"), "{ev}");
}
