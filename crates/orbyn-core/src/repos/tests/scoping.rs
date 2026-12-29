use super::*;

#[tokio::test]
async fn a_repo_id_names_the_repository_a_file_call_reads_and_writes() {
    let dir = TempDir::new();
    let core = core(&dir, true).await;
    let (main, other) = two_repos(&dir);
    let project = core.add_project(&path_text(&main)).await.unwrap().id;
    core.store.trust_project(&project, "user").unwrap();
    let added = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&other),
            },
        )
        .await
        .unwrap();
    core.trust_repo(&project, &added.id).await.unwrap();
    let thread = multi_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&added.id, "other", &other)],
    );
    // No repo_id is the primary repository; the same file name in the other repository is another file.
    let primary = core.read_file(&thread, "a.txt").await.unwrap();
    assert_eq!(primary.content, "one\n");
    let second = crate::in_repo(Some(added.id.clone()), core.read_file(&thread, "a.txt"))
        .await
        .unwrap();
    assert_eq!(second.content, "other\n");
    // A write goes to the named repository only, and its revision is that repository's.
    let write = |repo: Option<String>, base: &str| {
        let body = WriteFile {
            path: "a.txt".into(),
            content: "edited\n".into(),
            base_revision: Some(base.to_owned()),
            repo_id: repo.clone(),
        };
        let core = core.clone();
        let thread = thread.clone();
        async move {
            crate::in_repo(repo, async move {
                core.write_file(&thread, &body, "user").await
            })
            .await
        }
    };
    assert!(
        matches!(
            write(Some(added.id.clone()), &primary.revision).await,
            Err(CoreError::FileConflict { .. })
        ),
        "the primary's revision does not fit the other repository's file"
    );
    write(Some(added.id.clone()), &second.revision)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(other.join("a.txt")).unwrap(),
        "edited\n"
    );
    assert_eq!(
        std::fs::read_to_string(main.join("a.txt")).unwrap(),
        "one\n",
        "the primary is untouched"
    );
    // A path that leaves the named repository is refused, as is one that names a sibling.
    for path in ["../main/a.txt", "/etc/passwd"] {
        let escaped = crate::in_repo(Some(added.id.clone()), core.read_file(&thread, path)).await;
        assert_invalid(escaped, "outside this checkout");
    }
}

#[tokio::test]
async fn a_repo_id_opens_previews_and_the_outside_editor_in_the_named_repositorys_worktree() {
    let dir = TempDir::new();
    let core = core(&dir, true).await;
    let (main, other) = two_repos(&dir);
    let project = core.add_project(&path_text(&main)).await.unwrap().id;
    core.store.trust_project(&project, "user").unwrap();
    let added = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&other),
            },
        )
        .await
        .unwrap();
    core.trust_repo(&project, &added.id).await.unwrap();
    let thread = multi_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&added.id, "other", &other)],
    );
    // A file only the second repository has: the primary's preview does not see it, the named
    // repository's preview is that repository's file on disk.
    std::fs::write(other.join("only.txt"), "other only\n").unwrap();
    assert!(matches!(
        core.preview_file(&thread, "only.txt"),
        Err(CoreError::NotFound(_))
    ));
    let previewed = crate::in_repo(Some(added.id.clone()), async {
        core.preview_file(&thread, "only.txt")
    })
    .await
    .unwrap();
    assert_eq!(
        previewed,
        crate::util::canonicalize(&other.join("only.txt")).unwrap()
    );
    // The same name in the two repositories is two files, and each preview is its own.
    // With no repository named, a path is the thread's own folder's (the task folder), as a terminal
    // link's is: the primary's file is `<its folder name>/a.txt`, and a bare name is not found.
    let main_name = main.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        core.preview_file(&thread, &format!("{main_name}/a.txt"))
            .unwrap(),
        crate::util::canonicalize(&main.join("a.txt")).unwrap()
    );
    assert!(matches!(
        core.preview_file(&thread, "a.txt"),
        Err(CoreError::NotFound(_))
    ));
    let in_other = crate::in_repo(Some(added.id.clone()), async {
        core.preview_file(&thread, "a.txt")
    })
    .await
    .unwrap();
    assert_eq!(
        in_other,
        crate::util::canonicalize(&other.join("a.txt")).unwrap()
    );
    assert_eq!(std::fs::read_to_string(&in_other).unwrap(), "other\n");
    // A previewed path that leaves the named repository reads as not found, through `..` or
    // as an absolute path; its own file is still not a folder.
    for path in ["../main/a.txt", "/etc/passwd", ""] {
        assert!(
            matches!(
                crate::in_repo(Some(added.id.clone()), async {
                    core.preview_file(&thread, path)
                })
                .await,
                Err(CoreError::NotFound(_))
            ),
            "{path:?}"
        );
    }
    // The outside editor resolves the same file the same way; the editor itself is chosen
    // after the path, so an unknown one is refused only once the named repository's file
    // resolved, and a path outside that repository is refused before it.
    let edit = |path: &str| {
        let body = OpenInEditor {
            path: path.to_owned(),
            editor: "no-such-editor".into(),
            line: None,
            column: None,
            repo_id: None,
        };
        let core = core.clone();
        let thread = thread.clone();
        let repo = added.id.clone();
        async move { crate::in_repo(Some(repo), core.open_in_editor(&thread, &body, "user")).await }
    };
    assert!(matches!(edit("only.txt").await, Err(CoreError::Invalid(_))));
    assert!(matches!(
        edit("../main/a.txt").await,
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn a_git_action_commits_in_the_named_repository_only() {
    let dir = TempDir::new();
    let core = core(&dir, true).await;
    let (main, other) = two_repos(&dir);
    let project = core.add_project(&path_text(&main)).await.unwrap().id;
    core.store.trust_project(&project, "user").unwrap();
    let added = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&other),
            },
        )
        .await
        .unwrap();
    core.trust_repo(&project, &added.id).await.unwrap();
    let thread = multi_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&added.id, "other", &other)],
    );
    std::fs::write(other.join("new.txt"), "x\n").unwrap();
    let listed = core.thread_repos(&thread).await.unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].name, "main");
    assert!(listed.iter().all(|r| r.trusted && r.branch == "main"));
    let count = |path: &Path| {
        let out = std::process::Command::new("git")
            .args(["rev-list", "--count", "HEAD"])
            .current_dir(path)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    let action = GitAction {
        commit_message: Some("add new".into()),
        push: false,
        pull_request: None,
        repo_id: Some(added.id.clone()),
    };
    let result = crate::in_repo(
        Some(added.id.clone()),
        core.git_action(&thread, &action, "user"),
    )
    .await
    .unwrap();
    assert!(result.phases.iter().all(|p| p.ok), "{result:?}");
    assert_eq!(count(&other), "3");
    assert_eq!(count(&main), "1", "the primary repository got no commit");
}

#[tokio::test]
async fn an_unknown_untrusted_or_flagged_off_repository_is_refused_at_every_entry() {
    let dir = TempDir::new();
    let core = core(&dir, true).await;
    let (main, other) = two_repos(&dir);
    let project = core.add_project(&path_text(&main)).await.unwrap().id;
    core.store.trust_project(&project, "user").unwrap();
    let added = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&other),
            },
        )
        .await
        .unwrap();
    // Added but never trusted.
    let thread = multi_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&added.id, "other", &other)],
    );
    assert!(!core.thread_repos(&thread).await.unwrap()[1].trusted);
    let read = |repo: &str| {
        let core = core.clone();
        let thread = thread.clone();
        let repo = repo.to_owned();
        async move { crate::in_repo(Some(repo), core.read_file(&thread, "a.txt")).await }
    };
    assert!(matches!(
        read(&added.id).await,
        Err(CoreError::RepoUntrusted(_))
    ));
    assert!(matches!(read("no-such").await, Err(CoreError::NotFound(_))));
    // The preview opener and the outside editor read a file through the same resolver, so
    // they refuse the untrusted repository and an unknown one before anything else runs.
    let preview = |repo: &str| {
        let core = core.clone();
        let thread = thread.clone();
        let repo = repo.to_owned();
        async move {
            crate::in_repo(
                Some(repo),
                async move { core.preview_file(&thread, "a.txt") },
            )
            .await
        }
    };
    assert!(matches!(
        preview(&added.id).await,
        Err(CoreError::RepoUntrusted(_))
    ));
    assert!(matches!(
        preview("no-such").await,
        Err(CoreError::NotFound(_))
    ));
    let edit = |repo: &str| {
        let core = core.clone();
        let thread = thread.clone();
        let repo = repo.to_owned();
        let body = OpenInEditor {
            path: "a.txt".into(),
            editor: "no-such-editor".into(),
            line: None,
            column: None,
            repo_id: None,
        };
        async move { crate::in_repo(Some(repo), core.open_in_editor(&thread, &body, "user")).await }
    };
    assert!(matches!(
        edit(&added.id).await,
        Err(CoreError::RepoUntrusted(_))
    ));
    assert!(matches!(edit("no-such").await, Err(CoreError::NotFound(_))));
    let action = GitAction {
        commit_message: Some("x".into()),
        push: false,
        pull_request: None,
        repo_id: Some(added.id.clone()),
    };
    assert!(matches!(
        crate::in_repo(
            Some(added.id.clone()),
            core.git_action(&thread, &action, "user")
        )
        .await,
        Err(CoreError::RepoUntrusted(_))
    ));
    assert!(matches!(
        crate::in_repo(Some(added.id.clone()), core.ignored_files(&thread)).await,
        Err(CoreError::RepoUntrusted(_))
    ));
    assert!(matches!(
        crate::in_repo(Some("no-such".into()), core.ignored_files(&thread)).await,
        Err(CoreError::NotFound(_))
    ));
    let mutate_action = orbyn_contracts::ExplorerFileAction::CreateFile {
        path: "blocked.txt".into(),
    };
    assert!(matches!(
        crate::in_repo(
            Some(added.id.clone()),
            core.mutate_thread_files(&thread, &mutate_action, "user")
        )
        .await,
        Err(CoreError::RepoUntrusted(_))
    ));
    assert!(!other.join("blocked.txt").exists());
    assert!(matches!(
        crate::in_repo(
            Some("no-such".into()),
            core.mutate_thread_files(&thread, &mutate_action, "user")
        )
        .await,
        Err(CoreError::NotFound(_))
    ));
    assert!(
        core.read_file(&thread, "a.txt").await.is_ok(),
        "the primary still works"
    );
    // A repo_id on an ordinary thread is not found.
    let plain = core
        .store
        .create_thread(crate::store::NewThread {
            project_id: project.clone(),
            title: "p".into(),
            engine: "claude".into(),
            model: None,
            cwd: path_text(&main),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    assert_not_found(crate::in_repo(Some(project.clone()), core.read_file(&plain, "a.txt")).await);
    assert!(core.read_file(&plain, "a.txt").await.is_ok());
    assert!(core.preview_file(&plain, "a.txt").is_ok());
    assert!(matches!(
        crate::in_repo(Some(project.clone()), async {
            core.preview_file(&plain, "a.txt")
        })
        .await,
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        core.thread_repos(&plain).await,
        Err(CoreError::NotFound(_))
    ));
    // The flag gates the repo_id and the read of the repositories on the same populated store.
    assert_eq!(core.thread_repos(&thread).await.unwrap().len(), 2);
    drop(core);
    let mut off_config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    off_config.engines.lookup_latest = false;
    off_config.multi_repo = false;
    let flagged = Core::open(off_config).unwrap();
    assert!(
        flagged.read_file(&thread, "a.txt").await.is_ok(),
        "the thread still exists in the shared store when multi_repo is off"
    );
    assert_not_found(
        crate::in_repo(Some(added.id.clone()), flagged.read_file(&thread, "a.txt")).await,
    );
    assert!(matches!(
        flagged.thread_repos(&thread).await,
        Err(CoreError::NotFound(_))
    ));
}
