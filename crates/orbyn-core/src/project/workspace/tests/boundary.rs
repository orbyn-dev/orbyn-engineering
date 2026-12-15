use super::super::{check_target, resolve_project};
use super::*;
use crate::error::CoreError;
use crate::testing::link_dir;
use crate::util::canonicalize;

#[tokio::test]
async fn clone_lands_in_data_and_a_second_url_is_refused() {
    let dir = TempDir::new();
    let (workspace, _) = cloned(&dir).await;
    let root = workspace.root().unwrap();
    assert_eq!(
        root,
        canonicalize(&dir.path().join("data/workspace")).unwrap()
    );
    assert!(root.join("repo").is_dir());
    let again = workspace
        .setup(WorkspaceSetup {
            url: Some("elsewhere".into()),
            adopt_path: None,
        })
        .await;
    assert!(matches!(again, Err(CoreError::Invalid(_))));
}

#[tokio::test]
async fn adoption_stays_in_place_and_validates_the_boundary() {
    let dir = TempDir::new();
    let path = library(&dir.path().join("mine"));
    let workspace = service(&dir).await;
    let status = workspace.setup(adopt(&path)).await.unwrap();
    let library = status.library.unwrap();
    assert!(library.adopted);
    assert_eq!(Path::new(&library.path), path);
    assert!(library.native_skills || cfg!(windows));
}

#[tokio::test]
async fn adoption_refuses_incomplete_exposed_or_subdirectory_folders() {
    let dir = TempDir::new();
    let path = library(&dir.path().join("mine"));
    let workspace = service(&dir).await;
    let sub = workspace.setup(adopt(&path.join("skills"))).await;
    assert!(
        matches!(sub, Err(CoreError::WorkspaceRefused(_))),
        "{sub:?}"
    );

    std::fs::write(path.join(".gitignore"), "").unwrap();
    let exposed = workspace.setup(adopt(&path)).await;
    assert!(
        matches!(exposed, Err(CoreError::WorkspaceRefused(_))),
        "{exposed:?}"
    );

    std::fs::write(path.join(".gitignore"), "repo/\n").unwrap();
    std::fs::remove_file(path.join("AGENTS.md")).unwrap();
    let incomplete = workspace.setup(adopt(&path)).await;
    assert!(matches!(incomplete, Err(CoreError::WorkspaceRefused(_))));
}

#[tokio::test]
async fn linked_roots_and_targets_are_refused() {
    let dir = TempDir::new();
    let path = library(&dir.path().join("mine"));
    let link = dir.path().join("link");
    link_dir(&path, &link);
    let workspace = service(&dir).await;
    let Err(CoreError::WorkspaceRefused(reason)) = workspace.setup(adopt(&link)).await else {
        panic!("a linked library root was not refused");
    };
    assert_eq!(
        reason,
        format!(
            "{} is a symlink, which is not supported here.",
            link.display()
        ),
        "the link itself is named, not only refused"
    );

    std::fs::create_dir_all(path.join("repo")).unwrap();
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    run_git(&outside, &["init", "-q"]);
    let escape = path.join("repo/escape");
    link_dir(&outside, &escape);
    // A link is followed to its real folder, and the real folder is what counts.
    assert_eq!(
        check_target(&path, &escape).await.unwrap(),
        canonicalize(&outside).unwrap()
    );
}

/// The Windows twin of the symlinked root and target. A junction is a directory link that
/// needs no symbolic-link privilege, and a reparse point is refused like a symlink, so the
/// link's own path is never the registered root. A junction under `repo/` is followed to its
/// real folder, and the real folder is what the boundary checks.
#[cfg(windows)]
#[tokio::test]
async fn junctioned_roots_are_refused_and_targets_are_followed() {
    let dir = TempDir::new();
    let path = library(&dir.path().join("mine"));
    let link = dir.path().join("link");
    crate::testing::junction(&link, &path);
    let workspace = service(&dir).await;
    assert!(matches!(
        workspace.setup(adopt(&link)).await,
        Err(CoreError::WorkspaceRefused(_))
    ));

    std::fs::create_dir_all(path.join("repo")).unwrap();
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    run_git(&outside, &["init", "-q"]);
    let escape = path.join("repo").join("escape");
    crate::testing::junction(&escape, &outside);
    assert_eq!(
        check_target(&path, &escape).await.unwrap(),
        canonicalize(&outside).unwrap()
    );
}

/// The Windows twin of a removal walk over a read-only file: the walk removes the file and
/// the folder that holds it.
///
/// Windows-only because the fallback in the walk is `#[cfg(windows)]`; on Unix a read-only
/// file is deleted when its directory lets the entry be unlinked, so the same test would
/// pass for a different reason. From rustc 1.86 `fs::remove_file` deletes a read-only file
/// itself and leaves the attribute in place, so this pins the walk's contract rather than
/// the fallback's clear; 1.85 and earlier returned `PermissionDenied` for the same call,
/// which is what the fallback was written for.
#[cfg(windows)]
#[test]
fn a_read_only_file_is_removed_by_the_walk() {
    let dir = TempDir::new();
    let tree = dir.path().join("tree");
    std::fs::create_dir(&tree).unwrap();
    let file = tree.join("read-only.txt");
    std::fs::write(&file, "keep").unwrap();
    let mut perms = std::fs::metadata(&file).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&file, perms).unwrap();
    assert!(
        std::fs::metadata(&file).unwrap().permissions().readonly(),
        "the fixture must start read-only"
    );

    super::super::remove_path_no_follow(&tree).unwrap();

    assert!(!file.exists(), "the read-only file is gone");
    assert!(!tree.exists(), "the walk removes the folder too");
}

/// A fixture can sit under a `TEMP` path whose name holds `&`, which cmd.exe splits a bare
/// argument on: the junction helper must quote the paths it is given.
#[test]
fn a_link_is_created_under_a_folder_named_with_a_shell_character() {
    let dir = TempDir::new();
    let holder = dir.path().join("a&b");
    let target = holder.join("target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("probe.txt"), "here\n").unwrap();
    let link = holder.join("link");
    link_dir(&target, &link);
    assert_eq!(
        std::fs::read_to_string(link.join("probe.txt")).unwrap(),
        "here\n",
        "the link names the target folder"
    );
    crate::testing::unlink_dir(&link);
}

/// cmd.exe also expands `%NAME%` inside a quoted argument, which `mklink` needs, so a fixture under
/// `a%USERNAME%b` would be linked as `a<user>b`: the junction helper must hand the paths over so that
/// nothing expands them.
#[test]
fn a_link_is_created_under_a_folder_named_with_a_percent_expansion() {
    let dir = TempDir::new();
    let holder = dir.path().join("a%USERNAME%b");
    let target = holder.join("target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("probe.txt"), "here\n").unwrap();
    // The name the shell would expand to, so a link that expands is caught instead of only failing to link.
    let expanded = format!("a{}b", std::env::var("USERNAME").unwrap_or_default());
    std::fs::create_dir_all(dir.path().join(expanded)).unwrap();
    let link = holder.join("link");
    link_dir(&target, &link);
    assert_eq!(
        std::fs::read_to_string(link.join("probe.txt")).unwrap(),
        "here\n",
        "the link names the target folder, not an expanded name"
    );
    crate::testing::unlink_dir(&link);
}

#[tokio::test]
async fn the_library_is_refused_from_every_side() {
    let dir = TempDir::new();
    let root = library(&dir.path().join("mine"));
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join("app/src")).unwrap();
    std::fs::create_dir_all(root.join("skills/how/inner")).unwrap();
    run_git(&repo.join("app"), &["init", "-q"]);
    run_git(
        &repo.join("app"),
        &["config", "user.email", "t@example.com"],
    );
    run_git(&repo.join("app"), &["config", "user.name", "T"]);
    run_git(
        &repo.join("app"),
        &["commit", "-q", "--allow-empty", "-m", "x"],
    );
    let nested = resolve_project(&root, &repo.join("app")).await.unwrap();
    assert_eq!(nested.path, repo.join("app"));

    for (bad, expected) in [
        (
            root.clone(),
            "This is the skills library, or a folder containing it.",
        ),
        (
            root.join("skills/how/inner"),
            "This folder is inside the skills library.",
        ),
        (repo.clone(), "This folder is inside the skills library."),
        (
            dir.path().to_path_buf(),
            "This is the skills library, or a folder containing it.",
        ),
    ] {
        let Err(CoreError::WorkspaceRefused(reason)) = resolve_project(&root, &bad).await else {
            panic!("{bad:?} was not refused");
        };
        assert_eq!(reason, expected, "{bad:?}");
    }

    // A folder in a repository keeps the selected physical scope.
    let picked = resolve_project(&root, &repo.join("app/src")).await.unwrap();
    assert_eq!(picked.path, repo.join("app/src"));
    assert!(picked.is_git);

    // Any folder outside is fine, in Git or not.
    let plain = dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert!(!resolve_project(&root, &plain).await.unwrap().is_git);
    let Err(CoreError::WorkspaceRefused(reason)) =
        resolve_project(&root, Path::new("relative")).await
    else {
        panic!("a relative path was not refused");
    };
    assert_eq!(reason, "Use an absolute path.");

    // A link into the library is the library.
    let link = dir.path().join("link");
    link_dir(&root, &link);
    let Err(CoreError::WorkspaceRefused(reason)) = resolve_project(&root, &link).await else {
        panic!("a link to the library was not refused");
    };
    assert_eq!(
        reason,
        "This is the skills library, or a folder containing it."
    );

    // A linked worktree of the library is the library's history elsewhere.
    run_git(&root, &["config", "user.email", "t@example.com"]);
    run_git(&root, &["config", "user.name", "T"]);
    let worktree = dir.path().join("library-wt");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            worktree.to_str().unwrap(),
        ],
    );
    let Err(CoreError::WorkspaceRefused(reason)) = resolve_project(&root, &worktree).await else {
        panic!("a worktree of the library was not refused");
    };
    assert_eq!(reason, "This is a worktree of the skills library.");

    // An external clone's worktree parked under repo/ keeps its Git data outside.
    let external = dir.path().join("external");
    std::fs::create_dir_all(&external).unwrap();
    run_git(&external, &["init", "-q"]);
    run_git(&external, &["config", "user.email", "t@example.com"]);
    run_git(&external, &["config", "user.name", "T"]);
    run_git(&external, &["commit", "-q", "--allow-empty", "-m", "x"]);
    let linked = repo.join("linked");
    run_git(
        &external,
        &["worktree", "add", "-q", linked.to_str().unwrap()],
    );
    let Err(CoreError::WorkspaceRefused(reason)) = resolve_project(&root, &linked).await else {
        panic!("a worktree with Git data outside the workspace was not refused");
    };
    assert_eq!(reason, "This checkout's Git data is outside the workspace.");
}
