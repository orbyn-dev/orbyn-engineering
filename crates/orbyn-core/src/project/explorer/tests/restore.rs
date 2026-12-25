use super::*;
use crate::source_control::git::head_commit_blocking;
use std::fs;

#[tokio::test]
async fn thread_restore_retries_at_the_saved_tip_without_repeating_setup() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, _) = project(&core, &dir, "app").await;
    let thread = thread_in(&core, &project, Some("recover")).await;
    let binding = thread.worktree.as_ref().unwrap();
    let path = Path::new(&thread.cwd);
    // Introduce a setup action after thread creation. Recovery must never launch it.
    write(
        &path.join("orbyn.json"),
        r#"{"scripts":[{"name":"Setup","command":"echo setup > setup.log","runOnWorktreeCreate":true}]}"#,
    );
    write(&path.join("saved.txt"), "committed");
    commit_all(path, "saved on the linked branch");
    let tip = head_commit_blocking(path).unwrap();
    write(&path.join("saved.txt"), "uncommitted");
    let lost = dir.path().join("lost");
    fs::rename(path, &lost).unwrap();

    let preview = core.preview_thread_restore(&thread.id).await.unwrap();
    assert_eq!(preview.thread_id, thread.id);
    assert_eq!(preview.project_id, project.id);
    assert_eq!(preview.path, binding.path);
    assert_eq!(preview.branch, binding.branch);
    assert_eq!(preview.revision, tip);
    assert!(!preview.warning.is_empty());
    assert!(!path.exists());

    write(&path.join("mine.txt"), "keep");
    assert!(
        core.restore_thread_checkout(&thread.id, &preview, "test")
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(path.join("mine.txt")).unwrap(), "keep");
    fs::rename(path, dir.path().join("reused")).unwrap();
    let fresh = core.preview_thread_restore(&thread.id).await.unwrap();
    let confirmed = core
        .restore_thread_checkout(&thread.id, &fresh, "test")
        .await
        .unwrap();
    assert_eq!(confirmed.revision, tip);
    assert_eq!(head_commit_blocking(path).unwrap(), tip);
    assert_eq!(
        fs::read_to_string(path.join("saved.txt")).unwrap(),
        "committed"
    );
    assert_eq!(
        fs::read_to_string(lost.join("saved.txt")).unwrap(),
        "uncommitted"
    );
    let bound = core.store.thread(&thread.id).unwrap();
    assert_eq!(bound.cwd, thread.cwd);
    let restored = bound.worktree.unwrap();
    assert_eq!(restored.path, binding.path);
    assert_eq!(restored.branch, binding.branch);
    assert!(core.thread_setup(&thread.id).unwrap().is_none());
    assert!(!path.join("setup.log").exists());
}

#[tokio::test]
async fn thread_restore_rechecks_identity_revision_and_trust_at_confirmation() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, root) = project(&core, &dir, "app").await;
    let plain = thread_in(&core, &project, None).await;
    assert!(core.preview_thread_restore(&plain.id).await.is_err());
    let thread = thread_in(&core, &project, Some("recover")).await;
    let other = thread_in(&core, &project, Some("recover")).await;
    let path = Path::new(&thread.cwd);
    fs::rename(path, dir.path().join("lost")).unwrap();
    let preview = core.preview_thread_restore(&thread.id).await.unwrap();
    assert!(matches!(
        core.restore_thread_checkout(&other.id, &preview, "test")
            .await,
        Err(CoreError::Stale(_))
    ));
    let mut stale = preview.clone();
    stale.revision = "0".repeat(40);
    assert!(matches!(
        core.restore_thread_checkout(&thread.id, &stale, "test")
            .await,
        Err(CoreError::Stale(_))
    ));
    core.store.untrust_project_for_test(&project.id);
    assert!(core.preview_thread_restore(&thread.id).await.is_err());
    assert!(
        core.restore_thread_checkout(&thread.id, &preview, "test")
            .await
            .is_err()
    );
    assert!(!path.exists());
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "one\n");
}

#[tokio::test]
async fn thread_restore_rechecks_queued_and_active_work_on_the_shared_checkout() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, _) = project(&core, &dir, "app").await;
    let thread = thread_in(&core, &project, Some("shared")).await;
    let other = thread_in(&core, &project, Some("shared")).await;
    let path = Path::new(&thread.cwd);
    fs::rename(path, dir.path().join("lost")).unwrap();
    let preview = core.preview_thread_restore(&thread.id).await.unwrap();
    let queued = core.store.enqueue_scheduled(&other, "waiting").unwrap();
    assert!(matches!(
        core.restore_thread_checkout(&thread.id, &preview, "test")
            .await,
        Err(CoreError::RunsActive)
    ));
    assert_eq!(core.store.queued(&queued.id).unwrap().prompt, "waiting");
    let (run, _) = core.store.admit_next(&other.id, "test").unwrap().unwrap();
    assert!(matches!(
        core.restore_thread_checkout(&thread.id, &preview, "test")
            .await,
        Err(CoreError::RunsActive)
    ));
    assert_eq!(
        core.store.thread(&other.id).unwrap().active_run.unwrap().id,
        run.id
    );
    assert!(!path.exists());
}

#[tokio::test]
async fn thread_restore_fence_blocks_queue_console_move_and_deletion() {
    fn blocked<T>(result: Result<T>) {
        assert!(matches!(result, Err(CoreError::Invalid(_))));
    }
    let dir = TempDir::new();
    let core = std::sync::Arc::new(core(&dir).await);
    let (project, _) = project(&core, &dir, "app").await;
    let thread = thread_in(&core, &project, Some("recover")).await;
    let id = &thread.id;
    let path = Path::new(&thread.cwd);
    fs::rename(path, dir.path().join("lost")).unwrap();
    let fence = core.workspace.fence_removal(path);
    blocked(core.runs.enqueue(id, "queued", &[]));
    assert!(core.store.list_queue(id).unwrap().is_empty());
    blocked(core.open_engine_console(id, (80, 24), "test").await);
    // Moving to the same project would also clear the checkout binding.
    blocked(core.move_thread(id, Some(&project.id)));
    blocked(core.delete_thread(id, "test"));
    assert_eq!(core.store.thread(id).unwrap().cwd, thread.cwd);
    drop(fence);
    assert!(
        core.move_thread(id, Some(&project.id))
            .unwrap()
            .worktree
            .is_none()
    );
    core.delete_thread(id, "test").unwrap();
}
