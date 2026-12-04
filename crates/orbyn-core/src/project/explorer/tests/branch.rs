//! The `vcs-branch:` follower: the first read, a change after a cue, no frame for a cue that changes nothing, and the refusals.

use std::time::Duration;

use super::*;

async fn next_within(
    follow: &mut BranchFollow,
    wait: Duration,
) -> Option<orbyn_contracts::VcsBranch> {
    tokio::time::timeout(wait, follow.next())
        .await
        .ok()
        .flatten()
}

#[tokio::test]
async fn a_branch_switch_and_a_commit_ahead_of_upstream_are_sent_once_each() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    let origin = dir.path().join("origin.git");
    run_git(
        &dir.path().join("work"),
        &["init", "-q", "--bare", &origin.to_string_lossy()],
    );
    run_git(
        &root,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    );
    run_git(&root, &["push", "-q", "-u", "origin", "main"]);

    let mut follow = core
        .vcs_branch_follow(&[(project.id.clone(), id.clone())])
        .await
        .unwrap();
    let first = follow.next().await.unwrap();
    assert_eq!(first.branch.as_deref(), Some("main"));
    assert_eq!(first.upstream.as_deref(), Some("origin/main"));
    assert_eq!((first.ahead, first.behind), (0, 0));
    assert_eq!(
        (first.project_id.as_str(), first.worktree_id.as_str()),
        (project.id.as_str(), id.as_str())
    );

    // A cue with nothing changed sends nothing.
    core.explorer.changed(&project.id);
    assert!(
        next_within(&mut follow, Duration::from_millis(1500))
            .await
            .is_none()
    );

    // A commit on the tracked branch is one ahead.
    write(&root.join("b.txt"), "two\n");
    commit_all(&root, "second");
    core.explorer.changed(&project.id);
    let ahead = next_within(&mut follow, Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(
        (ahead.branch.as_deref(), ahead.ahead, ahead.behind),
        (Some("main"), 1, 0)
    );

    // A switch to a new branch without an upstream.
    run_git(&root, &["switch", "-q", "-c", "feature"]);
    core.explorer.changed(&project.id);
    let switched = next_within(&mut follow, Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(switched.branch.as_deref(), Some("feature"));
    assert_eq!(
        (switched.upstream, switched.ahead, switched.behind),
        (None, 0, 0)
    );
}

#[tokio::test]
async fn an_unknown_project_or_worktree_and_a_folder_outside_git_are_refused() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, _) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    refused(
        core.vcs_branch_follow(&[("nope".into(), id.clone())])
            .await
            .map(|_| ()),
    );
    refused(
        core.vcs_branch_follow(&[(project.id.clone(), "wt-0000000000000000".into())])
            .await
            .map(|_| ()),
    );
    let plain = dir.path().join("work/plain");
    std::fs::create_dir_all(&plain).unwrap();
    let folder = core.add_project(&plain.to_string_lossy()).await.unwrap();
    let folder = core.store.trust_project(&folder.id, "test").unwrap();
    let folder_id = main_id(&core, &folder).await;
    refused(
        core.vcs_branch_follow(&[(folder.id, folder_id)])
            .await
            .map(|_| ()),
    );
}

#[tokio::test]
async fn a_repository_with_no_commit_yet_reads_its_branch_and_an_empty_head() {
    let dir = TempDir::new();
    let unborn = dir.path().join("unborn");
    std::fs::create_dir_all(&unborn).unwrap();
    run_git(&unborn, &["init", "-q", "-b", "main"]);
    let position = crate::source_control::scm::checkout_position(&unborn)
        .await
        .unwrap();
    assert_eq!(position.branch.as_deref(), Some("main"));
    assert!(!position.detached);
    assert_eq!(position.head, "");
    assert_eq!((position.ahead, position.behind), (0, 0));
}
