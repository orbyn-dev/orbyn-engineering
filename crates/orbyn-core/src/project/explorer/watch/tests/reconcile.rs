use std::collections::BTreeSet;
use std::sync::Mutex;

use notify::EventKind;
use notify::event::ModifyKind;
use tokio_util::sync::CancellationToken;

use super::super::reconcile::{event_allowed, reconcile, scan_root};
use super::super::{RECONCILE_GAP, WatchState};
use super::*;
use crate::project::explorer::Guard;
use crate::testing::TempDir;

#[cfg(not(any(windows, target_os = "macos")))]
#[tokio::test]
async fn guarded_roots_and_links_are_never_watched_and_directory_count_is_bounded() {
    use super::super::MAX_DIRECTORIES;

    let dir = TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    write(&root.join("data/token"), "private");
    write(&root.join("repo/other/x"), "private");
    write(&root.join(".git/config"), "metadata");
    write(&root.join(".env"), "visible");
    for n in 0..(MAX_DIRECTORIES + 20) {
        std::fs::create_dir(root.join(format!("d{n}"))).unwrap();
    }
    let outside = TempDir::new();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), root.join("linked")).unwrap();
    #[cfg(windows)]
    assert!(
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(root.join("linked"))
            .arg(outside.path())
            .output()
            .unwrap()
            .status
            .success()
    );
    let guard = Guard::new(&root, &root.join("data"), Some(root.join("repo"))).unwrap();
    let mut resources = unwatched(&roomy());
    let cancel = CancellationToken::new();
    reconcile(&mut resources, &guard, &root, &cancel).unwrap();
    assert_eq!(resources.directories.len(), MAX_DIRECTORIES);
    let commits = resources.stats.commits;
    reconcile(&mut resources, &guard, &root, &cancel).unwrap();
    assert_eq!(
        resources.stats.commits, commits,
        "folders past the bound are never offered to the backend again"
    );
    for denied in ["data", "repo", ".git", "linked"] {
        assert!(
            !resources
                .directories
                .keys()
                .any(|path| path.starts_with(root.join(denied)))
        );
    }
    assert!(guard.read(".env", 100).is_ok());
    let denied = Guard::new(&root.join("data"), &root.join("data"), None).unwrap();
    assert!(reconcile(&mut resources, &denied, &root.join("data"), &cancel).is_err());
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn an_unchanged_tree_costs_no_native_call_and_a_change_costs_one_restart() {
    let dir = TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    for sub in ["a/b/c", "d"] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
    }
    let guard = Guard::new(&root, &root.join("data"), None).unwrap();
    let mut resources = unwatched(&roomy());
    let cancel = CancellationToken::new();
    reconcile(&mut resources, &guard, &root, &cancel).unwrap();
    assert_eq!(resources.directories.len(), 5);
    // One restart per level, not one per directory.
    assert_eq!(
        (
            resources.stats.added,
            resources.stats.removed,
            resources.stats.commits
        ),
        (5, 0, 4)
    );
    reconcile(&mut resources, &guard, &root, &cancel).unwrap();
    assert_eq!(
        (
            resources.stats.added,
            resources.stats.removed,
            resources.stats.commits
        ),
        (5, 0, 4),
        "nothing changed, so the backend is never touched"
    );
    std::fs::create_dir(root.join("d/e")).unwrap();
    reconcile(&mut resources, &guard, &root, &cancel).unwrap();
    assert_eq!(
        (
            resources.stats.added,
            resources.stats.removed,
            resources.stats.commits
        ),
        (6, 0, 5)
    );
    std::fs::remove_dir_all(root.join("a")).unwrap();
    reconcile(&mut resources, &guard, &root, &cancel).unwrap();
    assert_eq!(
        (
            resources.stats.added,
            resources.stats.removed,
            resources.stats.commits
        ),
        (6, 3, 6)
    );
    assert_eq!(resources.directories.len(), 3);
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn a_folder_that_vanished_or_cannot_be_read_is_skipped_but_the_root_is_not() {
    use super::super::reconcile::scan;

    let dir = TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join("kept/inner")).unwrap();
    let guard = Guard::new(&root, &root.join("data"), None).unwrap();
    let cancel = CancellationToken::new();
    let mut resources = unwatched(&roomy());
    // Queued while it existed and deleted before the scan reached it.
    scan(
        &mut resources,
        &guard,
        &root,
        &cancel,
        vec![root.clone(), root.join("ghost")],
    )
    .unwrap();
    assert!(resources.directories.contains_key(&root.join("kept/inner")));
    assert!(!resources.directories.contains_key(&root.join("ghost")));
    assert!(reconcile(&mut resources, &guard, &root.join("missing"), &cancel).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked_dir = root.join("locked");
        std::fs::create_dir(&locked_dir).unwrap();
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        let unreadable = std::fs::read_dir(&locked_dir).is_err();
        let result = reconcile(&mut resources, &guard, &root, &cancel);
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        result.unwrap();
        assert!(resources.directories.contains_key(&root.join("kept")));
        if unreadable {
            assert!(!resources.directories.contains_key(&locked_dir));
        }
    }
}

#[tokio::test]
async fn a_vanished_or_unreadable_subfolder_does_not_end_the_watch() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    std::fs::create_dir_all(root.join("doomed/deeper")).unwrap();
    #[cfg(unix)]
    let locked_dir = {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join("locked");
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        path
    };
    let watches = core
        .explorer_watch(&[(project.id.clone(), id)])
        .await
        .unwrap();
    let mut events = core.shell.watch();
    std::fs::remove_dir_all(root.join("doomed")).unwrap();
    changed(&mut events, &project.id).await;
    write(&root.join("after.txt"), "still announced");
    changed(&mut events, &project.id).await;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(!watches[0].state.stopped.is_cancelled());
    assert!(
        !locked(&watches[0].state.resources)
            .as_ref()
            .unwrap()
            .directories
            .contains_key(&root.join("doomed"))
    );
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn the_service_wide_directory_budget_caps_every_watch_and_returns_on_release() {
    let dir = TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    for n in 0..10 {
        std::fs::create_dir(root.join(format!("d{n}"))).unwrap();
    }
    let guard = Guard::new(&root, &root.join("data"), None).unwrap();
    let cancel = CancellationToken::new();
    let budget = Arc::new(Semaphore::new(3));
    let mut first = unwatched(&budget);
    reconcile(&mut first, &guard, &root, &cancel).unwrap();
    assert_eq!(first.directories.len(), 3);
    assert_eq!(budget.available_permits(), 0);
    let mut second = unwatched(&budget);
    assert!(
        reconcile(&mut second, &guard, &root, &cancel).is_err(),
        "no budget left for even the root"
    );
    drop(first);
    assert_eq!(budget.available_permits(), 3);
    reconcile(&mut second, &guard, &root, &cancel).unwrap();
    assert_eq!(second.directories.len(), 3);
}

#[test]
fn a_cancelled_scan_stops_without_touching_the_backend() {
    let dir = TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(root.join("a")).unwrap();
    let guard = Guard::new(&root, &root.join("data"), None).unwrap();
    let cancel = CancellationToken::new();
    cancel.cancel();
    let mut resources = unwatched(&roomy());
    reconcile(&mut resources, &guard, &root, &cancel).unwrap();
    assert_eq!(resources.stats.added, 0);
}

#[test]
fn revoking_never_waits_for_a_scan_that_holds_the_handles() {
    let state = WatchState {
        resources: Mutex::new(Some(unwatched(&roomy()))),
        stopped: CancellationToken::new(),
    };
    let scanning = locked(&state.resources);
    state.revoke();
    assert!(state.stopped.is_cancelled(), "the scan can see the stop");
    assert!(scanning.is_some(), "the scan drops the handles itself");
    drop(scanning);
    state.revoke();
    assert!(locked(&state.resources).is_none());
}

#[cfg(not(any(windows, target_os = "macos")))]
#[tokio::test]
async fn a_burst_of_new_folders_rebuilds_at_most_twice_and_loses_no_folder() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    let watches = core
        .explorer_watch(&[(project.id.clone(), id)])
        .await
        .unwrap();
    let mut events = core.shell.watch();
    let before = reconciles(&watches[0]);
    for n in 0..200 {
        std::fs::create_dir(root.join(format!("burst{n}"))).unwrap();
    }
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            changed(&mut events, &project.id).await;
            if locked(&watches[0].state.resources)
                .as_ref()
                .unwrap()
                .directories
                .contains_key(&root.join("burst199"))
            {
                break;
            }
        }
    })
    .await
    .expect("the trailing rebuild picks up the last folder");
    tokio::time::sleep(RECONCILE_GAP + RECONCILE_GAP / 2).await;
    let rebuilds = reconciles(&watches[0]) - before;
    assert!((1..=2).contains(&rebuilds), "{rebuilds} rebuilds");
}

#[tokio::test]
async fn plain_file_writes_announce_without_rebuilding_the_watched_set() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    for n in 0..200 {
        write(&root.join(format!("file{n}.txt")), "one");
    }
    let watches = core
        .explorer_watch(&[(project.id.clone(), id)])
        .await
        .unwrap();
    // Let events from setup settle before counting.
    tokio::time::sleep(RECONCILE_GAP * 2).await;
    let mut events = core.shell.watch();
    let before = reconciles(&watches[0]);
    for n in 0..200 {
        write(&root.join(format!("file{n}.txt")), "two");
    }
    changed(&mut events, &project.id).await;
    tokio::time::sleep(RECONCILE_GAP + RECONCILE_GAP / 2).await;
    assert_eq!(reconciles(&watches[0]), before);
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn a_folder_the_backend_reported_removed_is_watched_again_even_with_the_same_identity() {
    let dir = TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join("dist/inner")).unwrap();
    let guard = Guard::new(&root, &root.join("data"), None).unwrap();
    let cancel = CancellationToken::new();
    let mut resources = unwatched(&roomy());
    reconcile(&mut resources, &guard, &root, &cancel).unwrap();
    let stats = |r: &Resources| (r.stats.added, r.stats.removed, r.stats.commits);
    let before = stats(&resources);
    // Deleted and recreated within one rebuild window: the inode may be reused, so
    // only the removal event says that the backend dropped its watch.
    std::fs::remove_dir_all(root.join("dist")).unwrap();
    std::fs::create_dir_all(root.join("dist/inner")).unwrap();
    resources.rewatch.insert(root.join("dist"));
    reconcile(&mut resources, &guard, &root, &cancel).unwrap();
    let after = stats(&resources);
    assert_eq!(
        after.0 - before.0,
        2,
        "dist and dist/inner are watched again"
    );
    assert_eq!(after.1 - before.1, 2, "their old watches were replaced");
    assert!(resources.rewatch.is_empty(), "the marks are used up");
    reconcile(&mut resources, &guard, &root, &cancel).unwrap();
    assert_eq!(stats(&resources), after, "settled");
}

#[test]
fn a_recursive_root_watch_is_one_handle_and_costs_nothing_when_unchanged() {
    let dir = TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join("a/b/c")).unwrap();
    let guard = Guard::new(&root, &root.join("data"), None).unwrap();
    let cancel = CancellationToken::new();
    let budget = Arc::new(Semaphore::new(4));
    let mut resources = unwatched(&budget);
    let marks = BTreeSet::new();
    scan_root(&mut resources, &guard, &root, &cancel, &marks).unwrap();
    assert_eq!(resources.directories.len(), 1);
    assert_eq!(budget.available_permits(), 3);
    assert_eq!((resources.stats.added, resources.stats.commits), (1, 1));
    scan_root(&mut resources, &guard, &root, &cancel, &marks).unwrap();
    assert_eq!((resources.stats.added, resources.stats.commits), (1, 1));
    assert!(
        scan_root(
            &mut resources,
            &guard,
            &root.join("missing"),
            &cancel,
            &marks
        )
        .is_err()
    );
}

#[test]
fn events_inside_denied_folders_are_not_announced_by_the_recursive_watch() {
    let dir = TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    let guard = Guard::new(&root, &root.join("data"), Some(root.join("repo"))).unwrap();
    let at = |path: &str| Event::new(EventKind::Modify(ModifyKind::Any)).add_path(root.join(path));
    assert!(event_allowed(&guard, &root, &at("src/a.rs")));
    assert!(event_allowed(&guard, &root, &at(".env")));
    for denied in [
        ".git",
        ".git/index",
        "data",
        "data/token",
        "data/nested/secret",
        "repo",
        "repo/x/y",
        "src/.git/HEAD",
    ] {
        assert!(!event_allowed(&guard, &root, &at(denied)), "{denied}");
    }
    assert!(event_allowed(&guard, &root, &Event::new(EventKind::Any)));
}

#[cfg(any(windows, target_os = "macos"))]
#[tokio::test]
async fn watching_many_nested_worktrees_uses_one_directory_permit_per_root() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let mut pairs = Vec::with_capacity(10);
    for index in 0..10 {
        let (project, root) = project(&core, &dir, &format!("app-{index}")).await;
        for sub in ["src/a/b", "tests/unit/c", "docs/api/d"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        let id = main_id(&core, &project).await;
        pairs.push((project.id, id));
    }
    let watches = core.explorer_watch(&pairs).await.unwrap();
    assert_eq!(watches.len(), 10);
    assert_eq!(
        MAX_TOTAL_DIRECTORIES - core.explorer.watches.directories.available_permits(),
        10
    );
    assert_eq!(
        core.explorer.watches.slots.available_permits(),
        MAX_WATCHES - 10
    );
    drop(watches);
    assert_eq!(
        core.explorer.watches.directories.available_permits(),
        MAX_TOTAL_DIRECTORIES
    );
    assert_eq!(core.explorer.watches.slots.available_permits(), MAX_WATCHES);
}

#[tokio::test]
async fn a_fast_recreate_of_a_folder_keeps_announcing_writes_inside_it() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    std::fs::create_dir(root.join("dist")).unwrap();
    let watches = core
        .explorer_watch(&[(project.id.clone(), id)])
        .await
        .unwrap();
    let mut events = core.shell.watch();
    let before = reconciles(&watches[0]);
    std::fs::remove_dir_all(root.join("dist")).unwrap();
    std::fs::create_dir(root.join("dist")).unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        while reconciles(&watches[0]) == before {
            changed(&mut events, &project.id).await;
        }
    })
    .await
    .expect("the rebuild runs");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut events = core.shell.watch();
    write(&root.join("dist/out.js"), "built");
    changed(&mut events, &project.id).await;
}
