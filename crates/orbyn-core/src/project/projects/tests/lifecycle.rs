use super::*;

#[test]
fn slugs_are_plain_and_never_a_worktree_root() {
    assert_eq!(slug_of("My Project").unwrap(), "my-project");
    for name in ["app-wt", "..", "  "] {
        assert_eq!(
            refused_invalid(slug_of(name), name),
            "Choose another project name.",
            "{name:?}"
        );
    }
    assert_eq!(
        slug_of("../../etc").unwrap(),
        "etc",
        "separators cannot survive"
    );
    assert_eq!(name_from_url("git@github.com:a/b.git"), Some("b"));
    assert_eq!(name_from_url(r"C:\Users\me\source\tool.git\"), Some("tool"));
    assert_eq!(name_from_url(r"\\?\D:\work\app"), Some("app"));
    assert_eq!(name_from_url("https://x.test/a/b/"), Some("b"));
}

#[test]
fn project_name_checks_host_specific_rules() {
    for name in [
        "bad:name*?<x",
        "CONIN$",
        "conout$",
        "CON",
        "con.txt",
        "COM1",
        "Lpt³.txt",
        "name.",
        "name ",
    ] {
        assert_eq!(
            refused_invalid(validate_new_project_name(name, true), name),
            "Enter a valid project name without path separators or invalid characters.",
            "{name:?}"
        );
    }
    for name in ["Café Notes", "My project", "a.b", "widget-1"] {
        assert!(validate_new_project_name(name, true).is_ok(), "{name:?}");
        assert!(validate_new_project_name(name, false).is_ok(), "{name:?}");
    }
    assert!(validate_new_project_name("bad:name", false).is_ok());
}

#[test]
fn new_project_destination_checks_windows_folder_name_after_normalization() {
    for name in [" CON", "CON!", "😺CON", "lpt1!"] {
        assert_eq!(
            refused_invalid(validate_new_project_destination(name, None, true), name),
            "Enter a valid project name without path separators or invalid characters.",
            "{name:?}"
        );
    }
    assert!(validate_new_project_destination("Café Notes", None, true).is_ok());
    assert!(validate_new_project_destination(" CON", Some("/tmp/safe"), true).is_ok());
    for chosen in ["/tmp/CON.txt", "/tmp/conin$", "/tmp/CONOUT$"] {
        assert_eq!(
            refused_invalid(
                validate_new_project_destination("safe", Some(chosen), true),
                chosen
            ),
            "Enter a valid project name without path separators or invalid characters.",
            "{chosen}"
        );
    }
    assert!(validate_new_project_destination("safe", Some("/tmp/CON!"), true).is_ok());
    assert!(validate_new_project_destination("safe", Some("/tmp/CON.txt"), false).is_ok());
}

#[tokio::test]
async fn new_project_rejects_path_components_before_any_creation() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let base = dir.path().join("base");
    std::fs::create_dir(&base).unwrap();
    for name in [
        "../escape",
        "nested/name",
        r"nested\name",
        ".",
        "..",
        "bad\nname",
    ] {
        let chosen = base.join(name);
        let error = core
            .new_project(name, false, Some(chosen.to_str().unwrap()))
            .await
            .unwrap_err();
        assert!(matches!(error, CoreError::Invalid(_)), "{name:?}: {error}");
        assert!(
            error.to_string().contains("project name"),
            "{name:?}: {error}"
        );
        assert_eq!(
            refused_invalid(core.new_project(name, false, None).await, name),
            "Enter a valid project name without path separators or invalid characters.",
            "{name:?}"
        );
    }
    assert!(!dir.path().join("escape").exists());
    assert_eq!(std::fs::read_dir(&base).unwrap().count(), 0);
    let chosen = base.join("Café Notes");
    let project = core
        .new_project("Café Notes", false, Some(chosen.to_str().unwrap()))
        .await
        .unwrap();
    assert_eq!(PathBuf::from(project.path), chosen);
}

#[tokio::test]
async fn create_makes_a_nested_repository() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("App", false, None).await.unwrap();
    let path = PathBuf::from(&project.path);
    assert_eq!(path, core.workspace.repo_dir().unwrap().join("app"));
    assert!(path.join(".git").exists());
    assert!(!project.trusted);
    assert_eq!(
        refused_invalid(core.new_project("app", false, None).await, "duplicate slug"),
        "app already exists.",
        "slugs are unique"
    );
}

#[tokio::test]
async fn clone_lands_under_repo_and_a_failed_clone_leaves_nothing() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let source = source_repo(&dir.path().join("upstream"));
    let project = core
        .clone_project(source.to_str().unwrap(), None, None)
        .await
        .unwrap();
    assert!(Path::new(&project.path).ends_with(Path::new("repo").join("upstream")));
    assert!(Path::new(&project.path).join("a.txt").exists());

    let missing = dir.path().join("nowhere");
    // Git's own stderr names the missing repository, and that text varies by version: the fixed
    // claim is the variant. The next lines assert the failed clone left nothing behind.
    assert!(matches!(
        core.clone_project(missing.to_str().unwrap(), None, None)
            .await,
        Err(CoreError::Git(_))
    ));
    let leftovers: Vec<_> = std::fs::read_dir(core.workspace.repo_dir().unwrap())
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".incoming"))
        .collect();
    assert!(leftovers.is_empty());
    assert_eq!(
        refused_invalid(
            core.clone_project("--upload-pack=evil", None, None).await,
            "flag URL"
        ),
        "That URL is not valid."
    );
}

#[tokio::test]
async fn adding_registers_in_place_untrusted_and_touches_nothing() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let source = source_repo(&dir.path().join("mine"));
    std::fs::create_dir_all(source.join("sub")).unwrap();
    std::fs::write(source.join("new.txt"), "dirty").unwrap();
    let before = snapshot(&source);
    let picked = source.join("sub");
    let project = core.add_project(picked.to_str().unwrap()).await.unwrap();
    assert_eq!(
        PathBuf::from(&project.path),
        picked,
        "the selected physical folder is the project"
    );
    assert!(!project.trusted);
    assert!(!project.managed);
    assert_eq!(snapshot(&source), before);
    let repeat = core.add_project(picked.to_str().unwrap()).await;
    assert!(matches!(repeat, Err(CoreError::ProjectExists(_))));
    let parent = core.add_project(source.to_str().unwrap()).await.unwrap();
    assert_ne!(parent.id, project.id);
    assert_eq!(PathBuf::from(parent.path), source);
    assert!(!parent.trusted);
    let plain = dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert!(
        !core
            .add_project(plain.to_str().unwrap())
            .await
            .unwrap()
            .is_git
    );
    match core.add_project("relative").await {
        Err(CoreError::WorkspaceRefused(message)) => {
            assert_eq!(message, "Use an absolute path.");
        }
        other => panic!("expected WorkspaceRefused for a relative path, got {other:?}"),
    }
}

#[tokio::test]
async fn a_chosen_folder_takes_a_clone_or_a_new_project_and_stays_managed() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let source = source_repo(&dir.path().join("upstream"));
    let chosen = dir.path().join("chosen");
    let project = core
        .clone_project(
            source.to_str().unwrap(),
            None,
            Some(chosen.to_str().unwrap()),
        )
        .await
        .unwrap();
    assert_eq!(PathBuf::from(&project.path), chosen);
    assert!(project.managed);
    assert!(chosen.join("a.txt").exists());
    let again = core
        .new_project("x", false, Some(chosen.to_str().unwrap()))
        .await;
    // The fixed claim is the rule; the path inside the sentence is the one the test chose.
    match again {
        Err(CoreError::Invalid(message)) => assert!(
            message.ends_with("is not empty."),
            "a folder with files is not a destination: {message}"
        ),
        other => panic!("expected an Invalid refusal, got {other:?}"),
    }
    let root = core.workspace.root().unwrap();
    let inside = root.join("skills/new");
    match core
        .new_project("x", false, Some(inside.to_str().unwrap()))
        .await
    {
        Err(CoreError::WorkspaceRefused(message)) => {
            assert_eq!(message, "This folder is inside the skills library.");
        }
        other => panic!("expected WorkspaceRefused inside the library, got {other:?}"),
    }
}

#[tokio::test]
async fn removing_a_dirty_or_unpushed_project_needs_confirmation_and_never_cleans() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let path = PathBuf::from(&project.path);
    run_git(&path, &["config", "user.email", "t@example.com"]);
    run_git(&path, &["config", "user.name", "T"]);
    std::fs::write(path.join("a.txt"), "x").unwrap();
    commit_all(&path, "unpushed");
    std::fs::write(path.join("b.txt"), "dirty").unwrap();

    match core.remove_project(&project.id, false, true).await {
        Err(CoreError::ProjectHasWork { detail, .. }) => {
            assert_eq!(detail["unpushed_branches"][0], "main");
            assert_eq!(detail["dirty_files"].as_array().unwrap().len(), 1);
        }
        other => panic!("{other:?}"),
    }
    assert!(core.store.project(&project.id).is_ok());

    let removal = core.remove_project(&project.id, true, true).await.unwrap();
    assert!(!removal.files_removed);
    assert_eq!(removal.kept_path.as_deref(), Some(project.path.as_str()));
    assert!(
        path.join("b.txt").exists(),
        "confirmation never force-cleans"
    );
    assert!(core.store.list_projects().unwrap().is_empty());
}

#[tokio::test]
async fn a_clean_pushed_project_is_removed_with_its_files() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let source = source_repo(&dir.path().join("upstream"));
    let project = core
        .clone_project(source.to_str().unwrap(), None, None)
        .await
        .unwrap();
    let removal = core.remove_project(&project.id, false, true).await.unwrap();
    assert!(removal.files_removed);
    assert!(!Path::new(&project.path).exists());
}

/// A clean, pushed clone: the one case where `delete_files` removes the folder, so every extra thing it holds must stop that.
async fn clean_clone(dir: &TempDir, core: &Core) -> Project {
    let source = source_repo(&dir.path().join("upstream"));
    core.clone_project(source.to_str().unwrap(), None, None)
        .await
        .unwrap()
}

#[tokio::test]
async fn an_ignored_file_keeps_the_folder_without_asking() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = clean_clone(&dir, &core).await;
    let path = PathBuf::from(&project.path);
    // Ignored through the repository's own exclude file, so the tree is still clean and nothing is unpushed.
    std::fs::write(path.join(".git/info/exclude"), "cache.bin\n").unwrap();
    std::fs::write(path.join("cache.bin"), "built over an hour").unwrap();

    let removal = core.remove_project(&project.id, false, true).await.unwrap();
    assert!(!removal.files_removed);
    assert_eq!(removal.kept_path.as_deref(), Some(project.path.as_str()));
    assert!(path.join("cache.bin").exists(), "an ignored file is work");
    assert!(core.store.list_projects().unwrap().is_empty());
}

#[tokio::test]
async fn a_linked_worktree_keeps_the_folder_and_the_worktree() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = clean_clone(&dir, &core).await;
    let path = PathBuf::from(&project.path);
    let linked = dir.path().join("linked");
    run_git(
        &path,
        &[
            "worktree",
            "add",
            "-q",
            linked.to_str().unwrap(),
            "-b",
            "side",
        ],
    );
    // The new branch sits on a pushed commit, so nothing else is unsaved.
    let removal = core.remove_project(&project.id, false, true).await.unwrap();
    assert!(!removal.files_removed);
    assert!(path.join(".git").exists());
    assert!(linked.join(".git").exists(), "the worktree is untouched");
}

#[tokio::test]
async fn an_unpushed_branch_alone_needs_confirmation_and_the_folder_stays() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = clean_clone(&dir, &core).await;
    let path = PathBuf::from(&project.path);
    run_git(&path, &["config", "user.email", "t@example.com"]);
    run_git(&path, &["config", "user.name", "T"]);
    run_git(&path, &["checkout", "-q", "-b", "idea"]);
    std::fs::write(path.join("idea.txt"), "x").unwrap();
    commit_all(&path, "only here");
    // The working tree is clean: the only thing at stake is the commit on `idea`.
    match core.remove_project(&project.id, false, true).await {
        Err(CoreError::ProjectHasWork { detail, .. }) => {
            assert!(detail["dirty_files"].as_array().unwrap().is_empty());
            assert_eq!(detail["unpushed_branches"][0], "idea");
        }
        other => panic!("{other:?}"),
    }
    assert!(
        core.store.project(&project.id).is_ok(),
        "refused, not removed"
    );

    let removal = core.remove_project(&project.id, true, true).await.unwrap();
    assert!(!removal.files_removed);
    assert!(path.join("idea.txt").exists());
}

#[tokio::test]
async fn nothing_is_added_to_a_target_by_being_a_project() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("app", false, None).await.unwrap();
    let path = PathBuf::from(&project.path);
    let before = snapshot(&path);
    core.workspace
        .status(std::slice::from_ref(&project))
        .await
        .unwrap();
    assert_eq!(snapshot(&path), before);
}
