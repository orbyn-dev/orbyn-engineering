use super::preview_missing_worktree as preview_at;
use super::*;
use orbyn_util::testing::{link_dir, run_git};
use std::fs;

const BRANCH: &str = "feat/restore";
const REF: &str = "refs/heads/feat/restore";

async fn missing(dir: &TempDir, locked: bool) -> (PathBuf, PathBuf) {
    let root = orbyn_util::util::canonicalize(&repo(dir.path()).await).unwrap();
    let path = worktree_path(&root, "restore").unwrap();
    let destination = path.to_string_lossy();
    run_git(
        &root,
        &["worktree", "add", "-q", "-b", BRANCH, &destination],
    );
    fs::write(path.join("saved.txt"), "committed").unwrap();
    run_git(&path, &["add", "saved.txt"]);
    run_git(&path, &["commit", "-q", "-m", "saved"]);
    fs::write(path.join("saved.txt"), "unsaved").unwrap();
    if locked {
        run_git(&root, &["worktree", "lock", &path.to_string_lossy()]);
    }
    fs::rename(&path, dir.path().join("lost")).unwrap();
    (root, path)
}

async fn tip(root: &Path, name: &str) -> String {
    text(&git(root, &["rev-parse", "--verify", name]).await.unwrap())
}

#[tokio::test]
async fn restores_only_the_previewed_commit_without_running_checkout_hooks() {
    let dir = TempDir::new();
    let (root, path) = missing(&dir, false).await;
    let before = worktree_records_hardened(&root).await.unwrap();
    assert!(
        before
            .iter()
            .any(|r| r.prunable && r.branch.as_deref() == Some(BRANCH))
    );
    let saved = tip(&root, REF).await;
    assert_ne!(saved, tip(&root, "HEAD").await);
    let hooks = root.join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("post-checkout");
    fs::write(&hook, "#!/bin/sh\necho ran > hook-ran\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    run_git(
        &root,
        &["config", "core.hooksPath", &hooks.to_string_lossy()],
    );

    let preview = preview_at(&root, &path, BRANCH).await.unwrap();
    assert_eq!(preview.path, path);
    assert_eq!(preview.branch.as_deref(), Some(BRANCH));
    assert_eq!(preview.revision, saved);
    assert!(!path.exists());
    assert_eq!(before, worktree_records_hardened(&root).await.unwrap());

    let restored = restore_missing_worktree(&root, &preview).await.unwrap();
    assert_eq!(restored, preview);
    assert_eq!(tip(&path, "HEAD").await, saved);
    assert_eq!(
        text(&git(&path, &["symbolic-ref", "HEAD"]).await.unwrap()),
        REF
    );
    assert_eq!(
        fs::read_to_string(path.join("saved.txt")).unwrap(),
        "committed"
    );
    assert!(!path.join("hook-ran").exists());
    assert!(restore_missing_worktree(&root, &preview).await.is_err());
    assert_eq!(
        fs::read_to_string(dir.path().join("lost/saved.txt")).unwrap(),
        "unsaved"
    );
}

#[tokio::test]
async fn stale_preview_or_deleted_branch_never_restores_a_different_commit() {
    let dir = TempDir::new();
    let (root, path) = missing(&dir, false).await;
    let preview = preview_at(&root, &path, BRANCH).await.unwrap();
    run_git(&root, &["update-ref", REF, "HEAD"]);
    assert!(restore_missing_worktree(&root, &preview).await.is_err());
    assert_eq!(tip(&root, REF).await, tip(&root, "HEAD").await);
    assert!(!path.exists());

    run_git(&root, &["update-ref", "-d", REF]);
    assert!(preview_at(&root, &path, BRANCH).await.is_err());
    assert!(restore_missing_worktree(&root, &preview).await.is_err());
    assert!(!path.exists());
}

#[tokio::test]
async fn refuses_a_reused_folder_even_when_empty_and_preserves_its_files() {
    let dir = TempDir::new();
    let (root, path) = missing(&dir, false).await;
    let preview = preview_at(&root, &path, BRANCH).await.unwrap();
    fs::create_dir(&path).unwrap();
    assert!(restore_missing_worktree(&root, &preview).await.is_err());
    assert!(fs::read_dir(&path).unwrap().next().is_none());
    run_git(&path, &["init", "-q", "-b", BRANCH]);
    fs::write(path.join("keep"), "mine").unwrap();
    assert!(preview_at(&root, &path, BRANCH).await.is_err());
    assert!(restore_missing_worktree(&root, &preview).await.is_err());
    assert_eq!(fs::read_to_string(path.join("keep")).unwrap(), "mine");
    assert!(path.join(".git").is_dir());
}

#[tokio::test]
async fn refuses_another_repository_or_a_branch_now_checked_out_elsewhere() {
    let dir = TempDir::new();
    let (root, path) = missing(&dir, false).await;
    let preview = preview_at(&root, &path, BRANCH).await.unwrap();
    let other = repo(&dir.path().join("other")).await;
    run_git(&other, &["branch", BRANCH]);
    assert!(preview_at(&other, &path, BRANCH).await.is_err());
    assert!(restore_missing_worktree(&other, &preview).await.is_err());
    let elsewhere = dir.path().join("elsewhere");
    let destination = elsewhere.to_string_lossy();
    run_git(
        &root,
        &["worktree", "add", "-q", "--force", &destination, BRANCH],
    );
    assert!(preview_at(&root, &path, BRANCH).await.is_err());
    assert!(restore_missing_worktree(&root, &preview).await.is_err());
    assert_eq!(tip(&elsewhere, "HEAD").await, preview.revision);
    assert!(!path.exists());
}

#[tokio::test]
async fn refuses_locked_registration_and_a_replacement_link() {
    let dir = TempDir::new();
    let (root, path) = missing(&dir, true).await;
    assert!(preview_at(&root, &path, BRANCH).await.is_err());
    assert!(
        worktree_records_hardened(&root)
            .await
            .unwrap()
            .iter()
            .any(|r| r.locked)
    );
    run_git(&root, &["worktree", "unlock", &path.to_string_lossy()]);
    let preview = preview_at(&root, &path, BRANCH).await.unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    link_dir(&outside, &path);
    assert!(restore_missing_worktree(&root, &preview).await.is_err());
    assert!(fs::read_dir(&outside).unwrap().next().is_none());
}

#[tokio::test]
async fn restore_preserves_staged_content_that_is_not_in_the_commit() {
    let dir = TempDir::new();
    let (root, path) = missing(&dir, false).await;
    let preview = preview_at(&root, &path, BRANCH).await.unwrap();
    let lost = dir.path().join("lost");
    fs::rename(&lost, &path).unwrap();
    run_git(&path, &["add", "saved.txt"]);
    fs::rename(&path, &lost).unwrap();

    assert!(preview_at(&root, &path, BRANCH).await.is_err());
    assert!(restore_missing_worktree(&root, &preview).await.is_err());
    assert!(!path.exists());
    fs::rename(&lost, &path).unwrap();
    let staged = git(&path, &["show", ":saved.txt"]).await.unwrap();
    assert_eq!(text(&staged), "unsaved");
}

#[tokio::test]
async fn pending_index_lock_blocks_preview_and_restore_until_released() {
    let dir = TempDir::new();
    let (root, path) = missing(&dir, false).await;
    let preview = preview_at(&root, &path, BRANCH).await.unwrap();
    let lost = dir.path().join("lost");
    let admin = git(&lost, &["rev-parse", "--absolute-git-dir"])
        .await
        .unwrap();
    let lock = PathBuf::from(text(&admin)).join("index.lock");
    fs::write(&lock, b"pending index").unwrap();

    assert!(preview_at(&root, &path, BRANCH).await.is_err());
    assert!(restore_missing_worktree(&root, &preview).await.is_err());
    assert_eq!(fs::read(&lock).unwrap(), b"pending index");
    assert!(!path.exists());

    fs::remove_file(lock).unwrap();
    let restored = restore_missing_worktree(&root, &preview).await.unwrap();
    assert_eq!(restored, preview);
}
