//! The `vcs-branch:` follower: the first read, a change after a cue, no frame for a cue that changes nothing, and the refusals.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use super::branch_files::{Dirty, GitFiles};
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

/// A repository with `origin` as upstream of `main`, a follow on its main checkout, and the first frame consumed.
async fn followed_with_upstream(
    dir: &TempDir,
) -> (Arc<Core>, Project, PathBuf, String, BranchFollow) {
    let core = Arc::new(core(dir).await);
    let (project, root) = project(&core, dir, "app").await;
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
    assert_eq!(follow.next().await.unwrap().branch.as_deref(), Some("main"));
    (core, project, root, id, follow)
}

#[tokio::test]
async fn a_switch_made_outside_orbyn_is_seen_without_a_cue() {
    let dir = TempDir::new();
    let (_core, _project, root, _id, mut follow) = followed_with_upstream(&dir).await;
    run_git(&root, &["switch", "-q", "-c", "other"]);
    let switched = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the outside switch");
    assert_eq!(switched.branch.as_deref(), Some("other"));
    assert_eq!(switched.upstream, None);

    // A commit on the new branch changes its head; the watch followed the switch to the new ref.
    write(&root.join("c.txt"), "three\n");
    commit_all(&root, "third");
    let committed = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the commit on the new branch");
    assert_eq!(committed.branch.as_deref(), Some("other"));
    assert_ne!(committed.head, switched.head);

    // Back to a branch whose ref was packed away.
    run_git(&root, &["pack-refs", "--all"]);
    run_git(&root, &["switch", "-q", "main"]);
    let back = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the switch back");
    assert_eq!(back.branch.as_deref(), Some("main"));
}

#[tokio::test]
async fn a_commit_made_outside_orbyn_is_seen_without_a_cue() {
    let dir = TempDir::new();
    let (_core, _project, root, _id, mut follow) = followed_with_upstream(&dir).await;
    write(&root.join("b.txt"), "two\n");
    commit_all(&root, "second");
    let ahead = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the outside commit");
    assert_eq!(
        (ahead.branch.as_deref(), ahead.ahead, ahead.behind),
        (Some("main"), 1, 0)
    );
    // Nothing else happens: no further frame.
    assert!(
        next_within(&mut follow, Duration::from_millis(1500))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn a_switch_in_a_linked_worktree_is_seen_without_a_cue() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    let linked = dir.path().join("work/linked");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            &linked.to_string_lossy(),
        ],
    );
    let listed = core
        .explorer_worktrees(&project.id, None, false)
        .await
        .unwrap();
    let id = listed
        .worktrees
        .iter()
        .find(|worktree| !worktree.is_main)
        .expect("the linked worktree is listed")
        .id
        .clone();
    let mut follow = core
        .vcs_branch_follow(&[(project.id.clone(), id)])
        .await
        .unwrap();
    assert_eq!(follow.next().await.unwrap().branch.as_deref(), Some("side"));

    run_git(&linked, &["switch", "-q", "-c", "side-two"]);
    let switched = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the linked worktree's switch");
    assert_eq!(switched.branch.as_deref(), Some("side-two"));

    // The main checkout's own switch is not this worktree's.
    run_git(&root, &["switch", "-q", "-c", "elsewhere"]);
    assert!(
        next_within(&mut follow, Duration::from_millis(1500))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn a_switch_to_a_branch_at_the_same_commit_is_seen_though_no_file_changes() {
    // Nothing in the working tree changes and no cue arrives: only HEAD moves.
    let dir = TempDir::new();
    let (_core, _project, root, _id, mut follow) = followed_with_upstream(&dir).await;
    run_git(&root, &["switch", "-q", "-c", "same-commit"]);
    let frame = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the switch");
    assert_eq!(frame.branch.as_deref(), Some("same-commit"));
    run_git(&root, &["switch", "-q", "main"]);
    let back = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the switch back");
    assert_eq!(back.branch.as_deref(), Some("main"));
}

#[tokio::test]
async fn dropping_the_upstream_outside_orbyn_is_seen_without_a_cue() {
    // `--unset-upstream` rewrites only `.git/config`: HEAD and every ref stay put.
    let dir = TempDir::new();
    let (_core, _project, root, _id, mut follow) = followed_with_upstream(&dir).await;
    run_git(&root, &["branch", "--unset-upstream"]);
    let frame = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the dropped upstream");
    assert_eq!(frame.branch.as_deref(), Some("main"));
    assert_eq!(frame.upstream, None);
}

#[tokio::test]
async fn a_full_wake_channel_keeps_every_followed_worktree_pending() {
    // Worktree 0 floods a one-slot channel nobody reads; worktree 1's change must still be pending.
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (_a, root_a) = project(&core, &dir, "a").await;
    let (_b, root_b) = project(&core, &dir, "b").await;
    let (dirty, _wake) = Dirty::new(1);
    let _one = GitFiles::new(&root_a, 0, dirty.clone(), false)
        .await
        .expect("watch a");
    let _two = GitFiles::new(&root_b, 1, dirty.clone(), false)
        .await
        .expect("watch b");
    for _ in 0..5 {
        run_git(&root_a, &["switch", "-q", "-c", "a-one"]);
        run_git(&root_a, &["switch", "-q", "main"]);
        run_git(&root_a, &["branch", "-q", "-D", "a-one"]);
    }
    run_git(&root_b, &["switch", "-q", "-c", "b-one"]);
    let mut seen = BTreeSet::new();
    for _ in 0..100 {
        seen.extend(dirty.take());
        if seen.contains(&0) && seen.contains(&1) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(seen.contains(&0) && seen.contains(&1), "pending: {seen:?}");
}
