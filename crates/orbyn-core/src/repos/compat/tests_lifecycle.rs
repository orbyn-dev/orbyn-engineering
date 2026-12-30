use super::{
    assert_no_compat_worktrees, commit_file, init_git_repo, node_program, open_core,
    setup_two_repos,
};
use crate::testing::{TempDir, run_git};
use orbyn_contracts::{CompatCheckSpec, CompatPairOutcome, CreateCompatMatrix};
use std::time::Duration;

fn request(project: &str, client: &str, script: &std::path::Path) -> CreateCompatMatrix {
    CreateCompatMatrix {
        service_repo_id: project.into(),
        client_repo_id: client.into(),
        service_current_ref: "main".into(),
        service_candidate_ref: "candidate".into(),
        client_current_ref: "main".into(),
        client_candidate_ref: "main".into(),
        check: CompatCheckSpec {
            name: "Contract".into(),
            command: vec![node_program(), script.to_string_lossy().into_owned()],
            timeout_secs: 20,
            stateful_changes: false,
        },
    }
}

#[tokio::test]
async fn moved_inputs_expire_only_affected_results_before_execution() {
    let dir = TempDir::new();
    let core = open_core(&dir, true, true).await;
    let service = init_git_repo(&dir.path().join("service"));
    let client = init_git_repo(&dir.path().join("client"));
    commit_file(&service, "v", "1", "service");
    run_git(&service, &["checkout", "-q", "-b", "candidate"]);
    commit_file(&client, "v", "1", "client");
    let (project, repo) = setup_two_repos(&core, &service, &client).await;
    let check = dir.path().join("check.js");
    std::fs::write(&check, "process.exit(0)").unwrap();
    let m = core
        .create_compat_matrix(&project, request(&project, &repo, &check))
        .await
        .unwrap();
    let completed = super::run_and_wait(&core, &project, &m.id).await;
    assert!(
        completed
            .pairs
            .iter()
            .all(|p| p.outcome == CompatPairOutcome::Pass)
    );

    let next = commit_file(&service, "v", "2", "new candidate");
    assert!(core.run_compat_matrix(&project, &m.id).await.is_err());
    let changed = core.get_compat_matrix(&project, &m.id).unwrap();
    assert_eq!(changed.service_candidate_sha, next);
    assert_eq!(changed.pairs.iter().filter(|p| p.stale).count(), 2);
    assert!(
        changed
            .pairs
            .iter()
            .all(|p| p.stale == (p.service_sha == next))
    );

    std::fs::write(&check, "process.exit(2); // infrastructure failure").unwrap();
    assert!(core.run_compat_matrix(&project, &m.id).await.is_err());
    let changed = core.get_compat_matrix(&project, &m.id).unwrap();
    assert!(changed.pairs.iter().all(|p| p.stale));
    let failed = super::run_and_wait(&core, &project, &m.id).await;
    assert!(
        failed
            .pairs
            .iter()
            .all(|p| p.outcome == CompatPairOutcome::Error)
    );
    assert_no_compat_worktrees(&core);
}

#[tokio::test]
async fn losing_repo_access_stops_the_current_child_and_fences_late_success() {
    let dir = TempDir::new();
    let core = open_core(&dir, true, true).await;
    let service = init_git_repo(&dir.path().join("service"));
    let client = init_git_repo(&dir.path().join("client"));
    commit_file(&service, "v", "1", "service");
    run_git(&service, &["branch", "candidate"]);
    commit_file(&client, "v", "1", "client");
    let (project, repo) = setup_two_repos(&core, &service, &client).await;
    let check = dir.path().join("check.js");
    std::fs::write(
        &check,
        "require('fs').writeFileSync('started', 'yes'); setTimeout(() => {}, 15000)",
    )
    .unwrap();
    let m = core
        .create_compat_matrix(&project, request(&project, &repo, &check))
        .await
        .unwrap();
    core.run_compat_matrix(&project, &m.id).await.unwrap();
    let started = core
        .config
        .data_dir
        .join("compat")
        .join(&m.id)
        .join("current_current/service/started");
    let mut tick = tokio::time::interval(Duration::from_millis(25));
    tokio::time::timeout(Duration::from_secs(8), async {
        while !started.exists() {
            tick.tick().await;
        }
        core.remove_repo(&project, &repo).unwrap();
        while core.repos.compat.runs().contains_key(&m.id) {
            tick.tick().await;
        }
    })
    .await
    .unwrap();
    let stopped = core.get_compat_matrix(&project, &m.id).unwrap();
    assert!(
        stopped
            .pairs
            .iter()
            .all(|p| p.outcome == CompatPairOutcome::Cancelled)
    );
    assert_no_compat_worktrees(&core);
    let mut late = stopped.pairs[0].clone();
    late.outcome = CompatPairOutcome::Pass;
    assert!(
        !core
            .store
            .compat_record_pair_result(&m.id, m.generation, &late, &crate::util::now())
            .unwrap()
    );
}
