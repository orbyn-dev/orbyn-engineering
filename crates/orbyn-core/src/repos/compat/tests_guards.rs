use super::{
    commit_file, init_git_repo, node_program, open_core, pair_outcome, run_and_wait,
    setup_two_repos,
};

use orbyn_contracts::{
    AddRepoFolder, CompatCheckSpec, CompatOrder, CompatPairKind, CompatPairOutcome,
    CompatPairResult, CreateCompatMatrix, UpdateCompatMatrix,
};

use super::super::plan::compute_recommendation;
use crate::error::CoreError;
use crate::testing::{TempDir, run_git};

#[tokio::test]
async fn selective_invalidation_late_result_rejection_and_restart_recovery() {
    let dir = TempDir::new();
    let core = open_core(&dir, true, true).await;
    let node = node_program();

    let svc = init_git_repo(&dir.path().join("svc"));
    let cli = init_git_repo(&dir.path().join("cli"));
    let _s1 = commit_file(&svc, "v.txt", "1\n", "s1");
    run_git(&svc, &["checkout", "-q", "-b", "cand"]);
    let _s2 = commit_file(&svc, "v.txt", "2\n", "s2");
    run_git(&svc, &["checkout", "-q", "main"]);
    let _c1 = commit_file(&cli, "v.txt", "1\n", "c1");
    let (project_id, cli_id) = setup_two_repos(&core, &svc, &cli).await;

    let matrix = core
        .create_compat_matrix(
            &project_id,
            CreateCompatMatrix {
                service_repo_id: project_id.clone(),
                client_repo_id: cli_id,
                service_current_ref: "main".into(),
                service_candidate_ref: "cand".into(),
                client_current_ref: "main".into(),
                client_candidate_ref: "main".into(),
                check: CompatCheckSpec {
                    name: "Always pass".into(),
                    command: vec![node.clone(), "-e".into(), "process.exit(0)".into()],
                    timeout_secs: 15,
                    stateful_changes: false,
                },
            },
        )
        .await
        .unwrap();
    let ran = run_and_wait(&core, &project_id, &matrix.id).await;
    let cc_finished = ran
        .pairs
        .iter()
        .find(|p| p.pair == CompatPairKind::CurrentCurrent)
        .unwrap()
        .finished_at
        .clone();
    let cur_cand_finished = ran
        .pairs
        .iter()
        .find(|p| p.pair == CompatPairKind::CurrentCandidate)
        .unwrap()
        .finished_at
        .clone();

    // Advance ONLY service_candidate (`cand` branch).
    run_git(&svc, &["checkout", "-q", "cand"]);
    let s3 = commit_file(&svc, "v.txt", "3\n", "s3");
    run_git(&svc, &["checkout", "-q", "main"]);

    let updated = core
        .update_compat_matrix(
            &project_id,
            &matrix.id,
            UpdateCompatMatrix {
                service_current_ref: None,
                service_candidate_ref: Some("cand".into()),
                client_current_ref: None,
                client_candidate_ref: None,
                check: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.generation, 2);
    assert_eq!(updated.service_candidate_sha, s3);

    // CurrentCurrent and CurrentCandidate MUST stay Pass & non-stale; Candidate* MUST become stale/Unknown.
    let cc = updated
        .pairs
        .iter()
        .find(|p| p.pair == CompatPairKind::CurrentCurrent)
        .unwrap();
    let cur_cand = updated
        .pairs
        .iter()
        .find(|p| p.pair == CompatPairKind::CurrentCandidate)
        .unwrap();
    let cand_cur = updated
        .pairs
        .iter()
        .find(|p| p.pair == CompatPairKind::CandidateCurrent)
        .unwrap();
    let cand_cand = updated
        .pairs
        .iter()
        .find(|p| p.pair == CompatPairKind::CandidateCandidate)
        .unwrap();
    assert!(!cc.stale && cc.outcome == CompatPairOutcome::Pass);
    assert_eq!(cc.finished_at, cc_finished);
    assert!(!cur_cand.stale && cur_cand.outcome == CompatPairOutcome::Pass);
    assert_eq!(cur_cand.finished_at, cur_cand_finished);
    assert!(cand_cur.stale && cand_cur.outcome == CompatPairOutcome::Unknown);
    assert!(cand_cand.stale && cand_cand.outcome == CompatPairOutcome::Unknown);

    // Late-result rejection: an old generation write is discarded!
    let accepted = core
        .store
        .compat_record_pair_result(
            &matrix.id,
            1, // stale generation!
            &CompatPairResult {
                pair: CompatPairKind::CandidateCurrent,
                service_sha: s3.clone(),
                client_sha: updated.client_current_sha.clone(),
                check_fingerprint: updated.check_fingerprint.clone(),
                environment_fingerprint: updated.environment_fingerprint.clone(),
                outcome: CompatPairOutcome::Pass,
                exit_code: Some(0),
                duration_ms: Some(1),
                evidence: Some("late".into()),
                stale: false,
                stale_reason: None,
                finished_at: Some("2026-12-30T00:00:00Z".into()),
            },
            "2026-12-30T00:00:00Z",
        )
        .unwrap();
    assert!(!accepted);
    let after_late = core.get_compat_matrix(&project_id, &matrix.id).unwrap();
    assert_eq!(
        pair_outcome(&after_late, CompatPairKind::CandidateCurrent),
        CompatPairOutcome::Unknown
    );

    // Changing the check command invalidates ALL 4 pairs.
    let all_stale = core
        .update_compat_matrix(
            &project_id,
            &matrix.id,
            UpdateCompatMatrix {
                service_current_ref: None,
                service_candidate_ref: None,
                client_current_ref: None,
                client_candidate_ref: None,
                check: Some(CompatCheckSpec {
                    name: "Always pass v2".into(),
                    command: vec![node, "-e".into(), "process.exit(0)".into()],
                    timeout_secs: 20,
                    stateful_changes: false,
                }),
            },
        )
        .await
        .unwrap();
    assert!(
        all_stale
            .pairs
            .iter()
            .all(|p| p.stale && p.outcome == CompatPairOutcome::Unknown)
    );

    // Restart recovery: mark a pair `running` + leak a dir under data_dir/compat/, call compat_recover().
    assert!(
        core.store
            .compat_mark_pair_running(
                &matrix.id,
                CompatPairKind::CurrentCurrent,
                all_stale.generation,
                &all_stale.service_current_sha,
                &all_stale.client_current_sha,
                &all_stale.check_fingerprint,
                &all_stale.environment_fingerprint,
                "2026-12-30T00:00:01Z",
            )
            .unwrap()
    );
    let leaked = core
        .config
        .data_dir
        .join("compat")
        .join(&matrix.id)
        .join("current_current");
    std::fs::create_dir_all(&leaked).unwrap();
    std::fs::write(leaked.join("leftover"), "x").unwrap();

    let linked = leaked.join("service");
    run_git(
        &svc,
        &[
            "worktree",
            "add",
            "--detach",
            linked.to_str().unwrap(),
            "HEAD",
        ],
    );
    let unrelated = core.config.data_dir.join("compat/other-owner");
    std::fs::create_dir_all(&unrelated).unwrap();
    std::fs::write(unrelated.join("keep"), "preserve").unwrap();
    core.compat_recover();

    assert!(!leaked.exists());
    assert_eq!(
        std::fs::read_to_string(unrelated.join("keep")).unwrap(),
        "preserve"
    );
    let worktrees =
        crate::source_control::git::git_hardened(&svc, &["worktree", "list", "--porcelain"])
            .await
            .unwrap();
    assert!(!String::from_utf8_lossy(&worktrees).contains(&matrix.id));
    let recovered = core.get_compat_matrix(&project_id, &matrix.id).unwrap();
    let rec_cc = recovered
        .pairs
        .iter()
        .find(|p| p.pair == CompatPairKind::CurrentCurrent)
        .unwrap();
    assert_eq!(rec_cc.outcome, CompatPairOutcome::Cancelled);
    assert_eq!(
        rec_cc.evidence.as_deref(),
        Some("Interrupted by service restart")
    );
}

#[tokio::test]
async fn untrusted_repo_invalid_ref_and_feature_flags_are_enforced() {
    let dir = TempDir::new();
    let core = open_core(&dir, true, true).await;
    let svc = init_git_repo(&dir.path().join("svc"));
    let cli = init_git_repo(&dir.path().join("cli"));
    commit_file(&svc, "a.txt", "1\n", "s1");
    commit_file(&cli, "b.txt", "1\n", "c1");

    let project = core.add_project(&svc.to_string_lossy()).await.unwrap();
    core.trust_project(&project.id, "user").unwrap();
    let untrusted_cli = core
        .add_repo_folder(
            &project.id,
            AddRepoFolder {
                path: cli.to_string_lossy().into_owned(),
            },
        )
        .await
        .unwrap();

    // Untrusted repo -> 409 RepoUntrusted
    let err = core
        .create_compat_matrix(
            &project.id,
            CreateCompatMatrix {
                service_repo_id: project.id.clone(),
                client_repo_id: untrusted_cli.id.clone(),
                service_current_ref: "main".into(),
                service_candidate_ref: "main".into(),
                client_current_ref: "main".into(),
                client_candidate_ref: "main".into(),
                check: CompatCheckSpec {
                    name: "Check".into(),
                    command: vec!["true".into()],
                    timeout_secs: 5,
                    stateful_changes: false,
                },
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::RepoUntrusted(_)), "{err:?}");

    core.trust_repo(&project.id, &untrusted_cli.id)
        .await
        .unwrap();

    // Ref starting with `-` -> 400 Invalid
    let bad_ref = core
        .create_compat_matrix(
            &project.id,
            CreateCompatMatrix {
                service_repo_id: project.id.clone(),
                client_repo_id: untrusted_cli.id.clone(),
                service_current_ref: "--upload-pack=evil".into(),
                service_candidate_ref: "main".into(),
                client_current_ref: "main".into(),
                client_candidate_ref: "main".into(),
                check: CompatCheckSpec {
                    name: "Check".into(),
                    command: vec!["true".into()],
                    timeout_secs: 5,
                    stateful_changes: false,
                },
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(bad_ref, CoreError::Invalid(_)), "{bad_ref:?}");

    // Feature flag checks: multi_repo off vs repo_compatibility off
    let dir_no_mr = TempDir::new();
    let core_no_mr = open_core(&dir_no_mr, false, true).await;
    assert!(matches!(
        core_no_mr.list_compat_matrices("p1"),
        Err(CoreError::NotFound(ref s)) if s == "repositories"
    ));

    let dir_no_compat = TempDir::new();
    let core_no_compat = open_core(&dir_no_compat, true, false).await;
    assert!(matches!(
        core_no_compat.list_compat_matrices("p1"),
        Err(CoreError::NotFound(ref s)) if s == "repo_compatibility"
    ));
}

#[tokio::test]
async fn mismatched_project_cannot_stop_active_run_and_concurrent_run_returns_busy() {
    let dir = TempDir::new();
    let core = open_core(&dir, true, true).await;
    let node = node_program();

    let svc = init_git_repo(&dir.path().join("svc"));
    let cli = init_git_repo(&dir.path().join("cli"));
    let other_dir = init_git_repo(&dir.path().join("other"));
    commit_file(&svc, "a.txt", "1\n", "s1");
    commit_file(&cli, "b.txt", "1\n", "c1");
    commit_file(&other_dir, "o.txt", "1\n", "o1");

    let (project_id, cli_id) = setup_two_repos(&core, &svc, &cli).await;
    let other_project = core
        .add_project(&other_dir.to_string_lossy())
        .await
        .unwrap();
    core.trust_project(&other_project.id, "user").unwrap();

    let slow = core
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
                    name: "Slow run".into(),
                    command: vec![
                        node,
                        "-e".into(),
                        "setTimeout(() => process.exit(0), 1500)".into(),
                    ],
                    timeout_secs: 15,
                    stateful_changes: false,
                },
            },
        )
        .await
        .unwrap();

    let _started = core.run_compat_matrix(&project_id, &slow.id).await.unwrap();
    tokio::task::yield_now().await;

    // Concurrent run -> 409 CrewTaskBusy
    let busy = core
        .run_compat_matrix(&project_id, &slow.id)
        .await
        .unwrap_err();
    assert!(matches!(busy, CoreError::CrewTaskBusy(_)), "{busy:?}");

    // Mismatched project update/delete -> NotFound without cancelling owning project's run
    let wrong_upd = core
        .update_compat_matrix(
            &other_project.id,
            &slow.id,
            UpdateCompatMatrix {
                service_current_ref: None,
                service_candidate_ref: None,
                client_current_ref: None,
                client_candidate_ref: None,
                check: None,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(wrong_upd, CoreError::NotFound(_)), "{wrong_upd:?}");
    let wrong_del = core
        .delete_compat_matrix(&other_project.id, &slow.id)
        .await
        .unwrap_err();
    assert!(matches!(wrong_del, CoreError::NotFound(_)), "{wrong_del:?}");

    // Invalid ref on owning project update -> Invalid without cancelling active run
    let bad_upd = core
        .update_compat_matrix(
            &project_id,
            &slow.id,
            UpdateCompatMatrix {
                service_current_ref: Some("--bad-ref".into()),
                service_candidate_ref: None,
                client_current_ref: None,
                client_candidate_ref: None,
                check: None,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(bad_upd, CoreError::Invalid(_)), "{bad_upd:?}");

    // Owning project's run must still be active before we cancel it cleanly
    let still_active = core.get_compat_matrix(&project_id, &slow.id).unwrap();
    assert!(still_active.pairs.iter().any(|p| {
        matches!(
            p.outcome,
            CompatPairOutcome::Pending | CompatPairOutcome::Running
        )
    }));

    let cancelled = core
        .cancel_compat_matrix(&project_id, &slow.id)
        .await
        .unwrap();
    assert!(
        cancelled
            .pairs
            .iter()
            .all(|p| p.outcome == CompatPairOutcome::Cancelled)
    );
}

#[test]
fn recommendation_planner_handles_either_order_and_missing_evidence() {
    let make = |pair: CompatPairKind, outcome: CompatPairOutcome| CompatPairResult {
        pair,
        service_sha: "a".repeat(40),
        client_sha: "b".repeat(40),
        check_fingerprint: "c".into(),
        environment_fingerprint: "e".into(),
        outcome,
        exit_code: None,
        duration_ms: None,
        evidence: None,
        stale: false,
        stale_reason: None,
        finished_at: None,
    };
    let mut cells = [
        make(CompatPairKind::CurrentCurrent, CompatPairOutcome::Pass),
        make(CompatPairKind::CurrentCandidate, CompatPairOutcome::Pass),
        make(CompatPairKind::CandidateCurrent, CompatPairOutcome::Pass),
        make(CompatPairKind::CandidateCandidate, CompatPairOutcome::Pass),
    ];
    let either = compute_recommendation(&cells, false);
    assert_eq!(
        compute_recommendation(&cells, true).rollback_order,
        CompatOrder::Unknown
    );
    for (outcome, order) in [
        (CompatPairOutcome::Unknown, CompatOrder::Unknown),
        (CompatPairOutcome::ContractFail, CompatOrder::Blocked),
    ] {
        cells[3].outcome = outcome;
        assert_eq!(compute_recommendation(&cells, false).rollback_order, order);
    }
    assert_eq!(either.rollout_order, CompatOrder::EitherOrder);
    assert_eq!(either.rollback_order, CompatOrder::EitherOrder);
}
