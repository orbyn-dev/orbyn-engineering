use std::sync::atomic::Ordering;
use std::time::Duration;

use super::super::boundary::head;
use super::super::status::{STATUS_FRESH, STATUS_GIT_PROCESSES, gated, same_name_skills};
use super::*;
use crate::error::CoreError;

#[tokio::test]
async fn fetch_only_shows_incoming_without_moving() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned(&dir).await;
    let before = head(&workspace.root().unwrap()).await.unwrap();
    upstream_commit(&upstream, "new-file");
    let result = workspace.update(false).await.unwrap();
    assert!(!result.applied);
    assert_eq!(result.incoming.len(), 1);
    assert_eq!(result.incoming[0].subject, "new-file");
    assert_eq!(head(&workspace.root().unwrap()).await.unwrap(), before);
}

#[tokio::test]
async fn update_fast_forwards_audits_and_rolls_back() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    let before = head(&root).await.unwrap();
    upstream_commit(&upstream, "new-file");
    let result = workspace.update(true).await.unwrap();
    assert!(result.applied);
    assert!(root.join("new-file").exists());
    let back = workspace.rollback().await.unwrap();
    assert_eq!(back.revision, before);
    assert_eq!(head(&root).await.unwrap(), before);
    assert!(!root.join("new-file").exists());
    assert!(matches!(
        workspace.rollback().await,
        Err(CoreError::Invalid(_))
    ));
    let actions: Vec<String> = workspace
        .store
        .list_audit(None, 10)
        .unwrap()
        .into_iter()
        .map(|row| row.action)
        .collect();
    for action in [
        "workspace.update",
        "workspace.update.result",
        "workspace.rollback",
    ] {
        assert!(actions.iter().any(|row| row == action), "{action}");
    }
}

#[tokio::test]
async fn dirty_library_is_not_updated_and_its_edits_stay() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    upstream_commit(&upstream, "new-file");
    std::fs::write(root.join("AGENTS.md"), "local edit").unwrap();
    assert!(matches!(
        workspace.update(true).await,
        Err(CoreError::LibraryDirty(_))
    ));
    assert_eq!(
        std::fs::read_to_string(root.join("AGENTS.md")).unwrap(),
        "local edit"
    );
    assert!(workspace.status(&[]).await.unwrap().library.unwrap().dirty);
}

#[tokio::test]
async fn diverged_library_is_not_a_fast_forward() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    run_git(&root, &["config", "user.email", "t@example.com"]);
    run_git(&root, &["config", "user.name", "T"]);
    run_git(&root, &["commit", "-q", "--allow-empty", "-m", "local"]);
    let before = head(&root).await.unwrap();
    upstream_commit(&upstream, "new-file");
    assert!(matches!(
        workspace.update(true).await,
        Err(CoreError::NotFastForward(_))
    ));
    assert_eq!(head(&root).await.unwrap(), before);
}

#[tokio::test]
async fn rollback_refuses_once_the_library_moved_on() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    upstream_commit(&upstream, "new-file");
    workspace.update(true).await.unwrap();
    run_git(&root, &["config", "user.email", "t@example.com"]);
    run_git(&root, &["config", "user.name", "T"]);
    run_git(&root, &["commit", "-q", "--allow-empty", "-m", "local"]);
    assert!(matches!(
        workspace.rollback().await,
        Err(CoreError::NotFastForward(_))
    ));
}

#[cfg(unix)]
#[test]
fn plain_files_where_links_belong_turn_native_skills_off() {
    use super::super::boundary::native_skills_available;

    let dir = TempDir::new();
    let root = library(&dir.path().join("mine"));
    assert!(native_skills_available(&root));
    let link = root.join(".claude/skills/how");
    std::fs::remove_file(&link).unwrap();
    std::fs::write(&link, "../../skills/how").unwrap();
    assert!(!native_skills_available(&root));
}

#[cfg(unix)]
#[tokio::test]
async fn library_status_omits_windows_advice_when_links_fail_on_unix() {
    use super::super::WorkspaceState;
    use super::super::status::library_status;

    let dir = TempDir::new();
    let root = library(&dir.path().join("mine"));
    let link = root.join(".claude/skills/how");
    std::fs::remove_file(&link).unwrap();
    std::fs::write(&link, "../../skills/how").unwrap();
    let state = WorkspaceState {
        root,
        adopted: true,
        url: None,
        rollback: None,
        snapshot: None,
    };
    let status = library_status(&state, None).await;
    assert!(!status.native_skills);
    assert_eq!(
        status.problem.as_deref(),
        Some("Skill links did not materialize, so engines use the MCP skill route.")
    );
    assert!(!status.problem.unwrap().contains("Developer Mode"));
}

#[cfg(not(windows))]
#[test]
fn fallback_problem_message_omits_windows_advice_on_non_windows() {
    use super::super::status::fallback_problem_message;

    let message = fallback_problem_message();
    assert_eq!(
        message,
        "Skill links did not materialize, so engines use the MCP skill route."
    );
    assert!(!message.contains("On Windows"));
    assert!(!message.contains("Developer Mode"));
}

#[tokio::test]
async fn same_name_target_skills_are_reported_not_touched() {
    let dir = TempDir::new();
    let root = library(&dir.path().join("mine"));
    let target = root.join("repo/app");
    std::fs::create_dir_all(target.join(".claude/skills/how")).unwrap();
    assert_eq!(same_name_skills(&root, &target), [".claude/skills/how"]);
}

#[tokio::test]
async fn a_repeated_status_is_answered_from_the_cache_until_invalidated() {
    let dir = TempDir::new();
    let path = library(&dir.path().join("mine"));
    let workspace = service(&dir).await;
    workspace.setup(adopt(&path)).await.unwrap();
    let clean = workspace.status(&[]).await.unwrap();
    assert!(!clean.library.unwrap().dirty);

    std::fs::write(path.join("scratch.txt"), "x").unwrap();
    let cached = workspace.status(&[]).await.unwrap();
    assert!(!cached.library.unwrap().dirty, "second read hits Git again");

    workspace.invalidate_status();
    assert!(workspace.status(&[]).await.unwrap().library.unwrap().dirty);
}

#[tokio::test]
async fn a_saved_state_skips_the_cache() {
    let dir = TempDir::new();
    let path = library(&dir.path().join("mine"));
    let workspace = service(&dir).await;
    workspace.setup(adopt(&path)).await.unwrap();
    workspace.status(&[]).await.unwrap();
    std::fs::write(path.join("scratch.txt"), "x").unwrap();
    let state = workspace.current().unwrap();
    workspace.save(state).unwrap();
    assert!(workspace.status(&[]).await.unwrap().library.unwrap().dirty);
}

#[tokio::test]
async fn an_expired_status_answers_at_once_and_is_read_again_in_the_background() {
    let dir = TempDir::new();
    let path = library(&dir.path().join("mine"));
    let workspace = service(&dir).await;
    workspace.setup(adopt(&path)).await.unwrap();
    // Nothing kept yet: the call waits for the read.
    let first = workspace.status(&[]).await.unwrap();
    assert!(!first.library.unwrap().dirty);
    std::fs::write(path.join("scratch.txt"), "x").unwrap();
    workspace
        .status_reads
        .age_all(STATUS_FRESH + Duration::from_secs(1));
    let stale = workspace.status(&[]).await.unwrap();
    assert!(!stale.library.unwrap().dirty, "the kept answer is served");
    let mut dirty = false;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        dirty = workspace.status(&[]).await.unwrap().library.unwrap().dirty;
        if dirty {
            break;
        }
    }
    assert!(dirty, "the background read landed");
}

#[tokio::test]
async fn status_git_reads_never_exceed_the_shared_limit() {
    use std::sync::atomic::AtomicUsize;
    let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let reads = (0..40).map(|_| {
        let (now, most) = (now.clone(), most.clone());
        gated(async move {
            let running = now.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(running, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(5)).await;
            now.fetch_sub(1, Ordering::SeqCst);
        })
    });
    futures_util::future::join_all(reads).await;
    assert!(most.load(Ordering::SeqCst) <= STATUS_GIT_PROCESSES);
    assert!(most.load(Ordering::SeqCst) > 1, "reads still overlap");
}
