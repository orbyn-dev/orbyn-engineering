use super::super::RECURSIVE_ROOT_WATCH;
use super::*;
use crate::testing::TempDir;
use orbyn_contracts::{ExplorerChange, ExplorerReadOnlyReason};

#[tokio::test]
async fn external_edit_invalidates_fresh_status_and_pushes_without_polling() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    let watches = core
        .explorer_watch(&[(project.id.clone(), id.clone())])
        .await
        .unwrap();
    let first = core
        .explorer_tree(&project.id, &id, "", "", true)
        .await
        .unwrap();
    assert_eq!(entry(&first.entries, "a.txt").change, None);
    let mut events = core.shell.watch();
    write(&root.join("a.txt"), "external edit\n");
    // Initial background reads can also announce. Only an event triggers a
    // reread, exactly as in the client; no freshness timer or forced read runs.
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            changed(&mut events, &project.id).await;
            let next = core
                .explorer_tree(&project.id, &id, "", "", false)
                .await
                .unwrap();
            if entry(&next.entries, "a.txt").change == Some(ExplorerChange::Modified) {
                break;
            }
        }
    })
    .await
    .expect("external edit becomes visible from pushed events");
    drop(watches);
    assert_eq!(core.explorer.watches.slots.available_permits(), MAX_WATCHES);
}

#[tokio::test]
async fn windows_share_a_watch_and_the_last_disconnect_releases_every_handle() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, _) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    let pairs = [(project.id, id)];
    let first = core.explorer_watch(&pairs).await.unwrap();
    let second = core.explorer_watch(&pairs).await.unwrap();
    assert!(Arc::ptr_eq(&first[0], &second[0]));
    assert_eq!(
        core.explorer.watches.slots.available_permits(),
        MAX_WATCHES - 1
    );
    assert!(core.explorer.watches.directories.available_permits() < MAX_TOTAL_DIRECTORIES);
    drop(first);
    assert!(locked(&second[0].state.resources).is_some());
    drop(second);
    assert_eq!(core.explorer.watches.slots.available_permits(), MAX_WATCHES);
    assert_eq!(
        core.explorer.watches.directories.available_permits(),
        MAX_TOTAL_DIRECTORIES
    );
    assert!(core.explorer_watch(&[]).await.is_err());
    assert!(
        core.explorer_watch(&vec![pairs[0].clone(); 33])
            .await
            .is_err()
    );
}

#[tokio::test]
async fn an_externally_removed_root_announces_and_releases_its_watch() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let folder = dir.path().join("plain");
    write(&folder.join("a.txt"), "one");
    let project = core.add_project(&folder.to_string_lossy()).await.unwrap();
    let project = core.store.trust_project(&project.id, "test").unwrap();
    assert!(
        !project.is_git,
        "no asynchronous status announcements can mask the hint"
    );
    let id = main_id(&core, &project).await;
    let watches = core
        .explorer_watch(&[(project.id.clone(), id)])
        .await
        .unwrap();
    let mut events = core.shell.watch();
    // The subscription's initial hint was held before this receiver existed.
    events.held.clear();
    std::fs::remove_dir_all(&project.path).unwrap();
    tokio::time::timeout(Duration::from_secs(3), watches[0].stopped())
        .await
        .expect("removing the root revokes its native watch");
    changed(&mut events, &project.id).await;
    released(&watches[0]).await;
    assert_eq!(core.explorer.watches.slots.available_permits(), MAX_WATCHES);
    let listed = core
        .explorer_worktrees(&project.id, None, false)
        .await
        .unwrap();
    assert_eq!(
        listed.worktrees[0].read_only_reason,
        Some(ExplorerReadOnlyReason::Missing)
    );
}

#[tokio::test]
async fn project_removal_revokes_idle_watchers_without_a_filesystem_event() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, _) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    let watches = core
        .explorer_watch(&[(project.id.clone(), id)])
        .await
        .unwrap();
    core.store
        .remove_project_keeping_threads(&project.id, "test")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), watches[0].stopped())
        .await
        .unwrap();
    released(&watches[0]).await;
    assert_eq!(core.explorer.watches.slots.available_permits(), MAX_WATCHES);
}

#[tokio::test]
async fn untrusted_and_foreign_worktree_ids_never_allocate_watches() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, _) = project(&core, &dir, "app").await;
    let raw = repo(&dir.path().join("raw"));
    let untrusted = core.add_project(&raw.to_string_lossy()).await.unwrap();
    let id = main_id(&core, &project).await;
    assert!(matches!(
        core.explorer_watch(&[(untrusted.id, id)]).await,
        Err(CoreError::FolderUntrusted)
    ));
    assert!(
        core.explorer_watch(&[(project.id.clone(), "wt-0000000000000000".into())])
            .await
            .is_err()
    );
    let (other, _) = crate::project::explorer::tests::project(&core, &dir, "other").await;
    let foreign = main_id(&core, &other).await;
    assert!(
        core.explorer_watch(&[(project.id.clone(), foreign.clone())])
            .await
            .is_err()
    );
    assert!(
        core.explorer_watch(&[
            (other.id, foreign),
            (project.id, "wt-0000000000000000".into())
        ])
        .await
        .is_err()
    );
    assert_eq!(core.explorer.watches.slots.available_permits(), MAX_WATCHES);
}

#[tokio::test]
async fn an_atomic_save_and_a_new_directory_remain_observable() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    let watches = core
        .explorer_watch(&[(project.id.clone(), id.clone())])
        .await
        .unwrap();
    let mut events = core.shell.watch();
    write(&root.join("new folder/雪.txt"), "one");
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            changed(&mut events, &project.id).await;
            if locked(&watches[0].state.resources)
                .as_ref()
                .unwrap()
                .directories
                .contains_key(&root.join("new folder"))
                || RECURSIVE_ROOT_WATCH
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    write(&root.join("new folder/save.tmp"), "replacement");
    std::fs::rename(
        root.join("new folder/save.tmp"),
        root.join("new folder/雪.txt"),
    )
    .unwrap();
    changed(&mut events, &project.id).await;
    let file = core
        .explorer_file(&project.id, &id, "new folder/雪.txt")
        .await
        .unwrap();
    assert_eq!(file.content, "replacement");
}

#[tokio::test]
async fn the_service_watch_limit_refuses_admission_and_recovers_after_release() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, _) = project(&core, &dir, "app").await;
    let id = main_id(&core, &project).await;
    let reserved = core
        .explorer
        .watches
        .slots
        .clone()
        .acquire_many_owned(MAX_WATCHES as u32)
        .await
        .unwrap();
    let refused = core
        .explorer_watch(&[(project.id.clone(), id.clone())])
        .await
        .err()
        .expect("a full table refuses");
    assert_eq!(refused.status(), 503, "busy, not invalid: clients retry");
    drop(reserved);
    let watches = core.explorer_watch(&[(project.id, id)]).await.unwrap();
    assert_eq!(
        core.explorer.watches.slots.available_permits(),
        MAX_WATCHES - 1
    );
    drop(watches);
    assert_eq!(core.explorer.watches.slots.available_permits(), MAX_WATCHES);
}
