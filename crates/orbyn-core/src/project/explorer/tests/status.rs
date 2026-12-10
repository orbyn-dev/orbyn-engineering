//! The `vcs-status:` follower: initial read, dirty and untracked file changes, staging, commits, branch switches, cue dedupe,
//! multi-worktree attribution and refusals.

use std::collections::HashMap;
use std::time::Duration;

use super::*;

async fn next_within(
    follow: &mut StatusFollow,
    wait: Duration,
) -> Option<orbyn_contracts::VcsStatusUpdate> {
    tokio::time::timeout(wait, follow.next())
        .await
        .ok()
        .flatten()
}

#[tokio::test]
async fn initial_read_dirty_untracked_branch_switch_and_cue_dedupe() {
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
        .vcs_status_follow(&[(project.id.clone(), id.clone())])
        .await
        .unwrap();
    let first = follow.next().await.unwrap();
    assert_eq!(
        (first.project_id.as_str(), first.worktree_id.as_str()),
        (project.id.as_str(), id.as_str())
    );
    assert_eq!(first.status.branch.as_deref(), Some("main"));
    assert!(!first.status.detached);
    assert!(!first.status.head.is_empty());
    assert_eq!(first.status.upstream.as_deref(), Some("origin/main"));
    assert_eq!((first.status.ahead, first.status.behind), (0, 0));
    assert_eq!(
        (
            first.status.changed,
            first.status.untracked,
            first.status.conflicted,
        ),
        (0, 0, 0)
    );

    // A cue with nothing changed sends nothing.
    core.explorer.changed(&project.id);
    assert!(
        next_within(&mut follow, Duration::from_millis(1500))
            .await
            .is_none()
    );

    // An untracked file updates `untracked`.
    write(&root.join("loose.txt"), "loose\n");
    core.explorer.changed(&project.id);
    let untracked = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the untracked file");
    assert_eq!(
        (
            untracked.status.changed,
            untracked.status.untracked,
            untracked.status.conflicted,
        ),
        (0, 1, 0)
    );

    // A tracked modification updates `changed`.
    write(&root.join("a.txt"), "two\n");
    core.explorer.changed(&project.id);
    let dirty = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the modified file");
    assert_eq!(
        (
            dirty.status.changed,
            dirty.status.untracked,
            dirty.status.conflicted,
        ),
        (1, 1, 0)
    );

    // Staging the untracked file outside Orbyn (no working-tree file write, no cue) moves it from `untracked` to `changed`.
    run_git(&root, &["add", "loose.txt"]);
    let staged = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for staging via .git/index");
    assert_eq!(
        (
            staged.status.changed,
            staged.status.untracked,
            staged.status.conflicted,
        ),
        (2, 0, 0)
    );

    // Committing outside Orbyn clears dirty counts and moves ahead of upstream.
    commit_all(&root, "second");
    let committed = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the commit");
    assert_eq!(
        (
            committed.status.ahead,
            committed.status.behind,
            committed.status.changed,
            committed.status.untracked,
        ),
        (1, 0, 0, 0)
    );
    assert_ne!(committed.status.head, first.status.head);

    // A switch without touching working-tree files sends the new branch.
    run_git(&root, &["switch", "-q", "-c", "feature"]);
    let switched = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the branch switch");
    assert_eq!(switched.status.branch.as_deref(), Some("feature"));
    assert_eq!(switched.status.upstream, None);
    assert_eq!((switched.status.ahead, switched.status.behind), (0, 0));
}

#[tokio::test]
async fn multiple_worktrees_report_their_own_ids_and_unchanged_pairs_do_not_reemit() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    let main = main_id(&core, &project).await;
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
        .explorer_worktrees(&project.id, None, true)
        .await
        .unwrap();
    let side = listed
        .worktrees
        .iter()
        .find(|worktree| !worktree.is_main)
        .expect("the linked worktree is listed")
        .id
        .clone();

    let mut follow = core
        .vcs_status_follow(&[
            (project.id.clone(), main.clone()),
            (project.id.clone(), side.clone()),
        ])
        .await
        .unwrap();
    let mut initial = HashMap::new();
    for _ in 0..2 {
        let frame = follow.next().await.unwrap();
        assert_eq!(frame.project_id, project.id);
        initial.insert(frame.worktree_id.clone(), frame);
    }
    assert_eq!(initial[&main].status.branch.as_deref(), Some("main"));
    assert_eq!(initial[&side].status.branch.as_deref(), Some("side"));

    // A cue for the project with a change only in `side` sends only `side`.
    write(&linked.join("note.txt"), "hi\n");
    core.explorer.changed(&project.id);
    let update = next_within(&mut follow, Duration::from_secs(10))
        .await
        .expect("a frame for the linked worktree");
    assert_eq!(update.project_id, project.id);
    assert_eq!(update.worktree_id, side);
    assert_eq!(update.status.untracked, 1);
    assert!(
        next_within(&mut follow, Duration::from_millis(1500))
            .await
            .is_none(),
        "the unchanged main worktree does not re-emit"
    );
}

#[tokio::test]
async fn an_unknown_project_or_worktree_and_a_folder_outside_git_are_refused() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, _) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    refused(
        core.vcs_status_follow(&[("nope".into(), id.clone())])
            .await
            .map(|_| ()),
    );
    refused(
        core.vcs_status_follow(&[(project.id.clone(), "wt-0000000000000000".into())])
            .await
            .map(|_| ()),
    );
    let plain = dir.path().join("work/plain");
    std::fs::create_dir_all(&plain).unwrap();
    let folder = core.add_project(&plain.to_string_lossy()).await.unwrap();
    let folder = core.store.trust_project(&folder.id, "test").unwrap();
    let folder_id = main_id(&core, &folder).await;
    refused(
        core.vcs_status_follow(&[(folder.id, folder_id)])
            .await
            .map(|_| ()),
    );
}
