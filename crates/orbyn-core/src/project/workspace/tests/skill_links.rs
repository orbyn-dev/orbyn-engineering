use super::super::boundary::is_skill_link_path;
#[cfg(unix)]
use super::super::boundary::{dirty_files, native_skills_available};
#[cfg(unix)]
use super::*;
#[cfg(unix)]
use crate::error::CoreError;
#[cfg(unix)]
use crate::source_control::git::{git, text};

#[test]
fn skill_link_path_matches_only_host_skill_entries() {
    for valid in [
        ".agents/skills/architect",
        ".claude/skills/how",
        ".junie/skills/tdd",
        ".kiro/skills/plan",
        ".cursor/skills/nested/link",
    ] {
        assert!(is_skill_link_path(valid), "expected valid: {valid}");
    }
    for invalid in [
        "",
        "AGENTS.md",
        "skills/how",
        ".agents/skills",
        ".agents/skills/",
        ".agents/other/how",
        ".git/skills/how",
        "./skills/how",
        "../skills/how",
        ".agents/skills/..",
        ".agents/skills/../how",
        ".agents/skills/.",
        ".agents/skills//how",
    ] {
        assert!(!is_skill_link_path(invalid), "expected invalid: {invalid}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn fresh_clone_persists_core_symlinks_true() {
    let dir = TempDir::new();
    let (workspace, _) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    let configured = text(
        &git(&root, &["config", "--local", "--get", "core.symlinks"])
            .await
            .unwrap(),
    );
    assert_eq!(configured, "true");
    assert!(native_skills_available(&root));
}

#[cfg(unix)]
fn library_with_four_hosts(root: &Path) -> PathBuf {
    let root = library(root);
    for host in [".junie", ".kiro"] {
        let links = root.join(host).join("skills");
        std::fs::create_dir_all(&links).unwrap();
        std::os::unix::fs::symlink("../../skills/how", links.join("how")).unwrap();
    }
    run_git(&root, &["add", "."]);
    run_git(&root, &["commit", "-q", "-m", "extra host skill links"]);
    root
}

#[cfg(unix)]
async fn cloned_four_hosts(dir: &TempDir) -> (Arc<Workspace>, PathBuf) {
    let upstream = library_with_four_hosts(&dir.path().join("upstream"));
    let workspace = service(dir).await;
    workspace
        .setup(WorkspaceSetup {
            url: Some(upstream.to_string_lossy().into_owned()),
            adopt_path: None,
        })
        .await
        .unwrap();
    (workspace, upstream)
}

#[cfg(unix)]
fn remove_host_skill_links(root: &Path) {
    for host in [".agents", ".claude", ".junie", ".kiro"] {
        std::fs::remove_file(root.join(host).join("skills/how")).unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn deleted_tracked_skill_symlinks_self_heal_across_status_identity_and_update() {
    let dir = TempDir::new();
    let (workspace, upstream) = cloned_four_hosts(&dir).await;
    let root = workspace.root().unwrap();

    // 1. status() self-heals deleted tracked skill symlinks.
    remove_host_skill_links(&root);
    assert!(!native_skills_available(&root));
    workspace.invalidate_status();
    let status = workspace.status(&[]).await.unwrap().library.unwrap();
    assert!(status.native_skills);
    assert!(!status.dirty, "{:?}", status.dirty_files);
    assert!(status.problem.is_none(), "{:?}", status.problem);

    // 2. identity() self-heals deleted tracked skill symlinks.
    remove_host_skill_links(&root);
    let (_, dirty) = workspace.identity().await.unwrap();
    assert!(!dirty);
    assert!(native_skills_available(&root));

    // 3. update(true) self-heals deleted tracked skill symlinks and fast-forwards.
    upstream_commit(&upstream, "incoming.txt");
    remove_host_skill_links(&root);
    let result = workspace.update(true).await.unwrap();
    assert!(result.applied);
    assert!(root.join("incoming.txt").is_file());
    assert!(native_skills_available(&root));
    assert!(dirty_files(&root).await.unwrap().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn skill_link_repair_preserves_real_user_edits_and_refuses_update() {
    let dir = TempDir::new();
    let upstream = library_with_four_hosts(&dir.path().join("upstream"));
    // Add a tracked regular file (mode 100644) under .agents/skills/ to verify
    // only tracked 120000 symlinks are ever restored, and a tracked file sorting
    // before `.agents/` so we can test staged renames (`R `) in porcelain `-z`.
    std::fs::write(upstream.join(".agents/skills/README.md"), "keep deleted\n").unwrap();
    std::fs::write(upstream.join(".a-rename-src"), "rename me\n").unwrap();
    run_git(&upstream, &["add", "."]);
    run_git(&upstream, &["commit", "-q", "-m", "regular files"]);

    let workspace = service(&dir).await;
    workspace
        .setup(WorkspaceSetup {
            url: Some(upstream.to_string_lossy().into_owned()),
            adopt_path: None,
        })
        .await
        .unwrap();
    let root = workspace.root().unwrap();
    upstream_commit(&upstream, "incoming.txt");

    // Staged rename (`R `) emits a second NUL-terminated path before `.agents/...`;
    // the parser must consume it without desyncing subsequent `" D"` entries.
    run_git(&root, &["mv", ".a-rename-src", ".a-rename-dst"]);
    // Unstaged deletions of tracked 120000 symlinks.
    for host in [".agents", ".junie"] {
        std::fs::remove_file(root.join(host).join("skills/how")).unwrap();
    }
    // Tracked skill symlink replaced by a plain file (` T` typechange, as on
    // Windows without Developer Mode) must NOT be overwritten.
    let typechange = root.join(".kiro/skills/how");
    std::fs::remove_file(&typechange).unwrap();
    std::fs::write(&typechange, "../../skills/how").unwrap();
    // Staged deletion of a symlink (status "D ") must NOT be undone.
    run_git(&root, &["rm", "-q", "--cached", ".claude/skills/how"]);
    std::fs::remove_file(root.join(".claude/skills/how")).unwrap();
    // Deleted tracked non-symlink (mode 100644) must NOT be restored.
    std::fs::remove_file(root.join(".agents/skills/README.md")).unwrap();
    // Modified tracked file and untracked file must stay intact.
    std::fs::write(root.join("AGENTS.md"), "my real edit\n").unwrap();
    std::fs::write(root.join("notes.txt"), "untracked note\n").unwrap();

    assert!(matches!(
        workspace.update(true).await,
        Err(CoreError::LibraryDirty(_))
    ));

    // Unstaged 120000 symlinks after the staged rename were restored.
    for host in [".agents", ".junie"] {
        assert!(
            std::fs::symlink_metadata(root.join(host).join("skills/how"))
                .is_ok_and(|meta| meta.file_type().is_symlink()),
            "{host}/skills/how should be restored"
        );
    }
    // Typechanged plain file (` T`) was preserved untouched.
    assert!(
        std::fs::symlink_metadata(&typechange).is_ok_and(|meta| meta.file_type().is_file()),
        ".kiro/skills/how typechange must remain a plain file"
    );
    assert_eq!(
        std::fs::read_to_string(&typechange).unwrap(),
        "../../skills/how"
    );
    // Staged rename, real user edits, and non-symlink / staged deletions were preserved.
    assert_eq!(
        std::fs::read_to_string(root.join(".a-rename-dst")).unwrap(),
        "rename me\n"
    );
    assert!(!root.join(".a-rename-src").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("AGENTS.md")).unwrap(),
        "my real edit\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("notes.txt")).unwrap(),
        "untracked note\n"
    );
    assert!(!root.join(".claude/skills/how").exists());
    assert!(!root.join(".agents/skills/README.md").exists());
    assert!(workspace.identity().await.unwrap().1);
}

#[cfg(unix)]
#[tokio::test]
async fn adopted_workspace_is_never_auto_repaired() {
    let dir = TempDir::new();
    let path = library(&dir.path().join("mine"));
    let workspace = service(&dir).await;
    workspace.setup(adopt(&path)).await.unwrap();

    let link = path.join(".claude/skills/how");
    std::fs::remove_file(&link).unwrap();
    workspace.invalidate_status();

    let status = workspace.status(&[]).await.unwrap().library.unwrap();
    assert!(status.adopted);
    assert!(status.dirty);
    assert!(!status.native_skills);
    assert!(
        std::fs::symlink_metadata(&link).is_err(),
        "adopted workspace must never be modified"
    );
    assert!(workspace.identity().await.unwrap().1);
    assert!(std::fs::symlink_metadata(&link).is_err());
}
