use super::*;

fn pull_of(number: u64, title: &str, state: &str) -> orbyn_contracts::PullRequest {
    orbyn_contracts::PullRequest {
        number,
        title: title.into(),
        url: format!("https://example.test/pull/{number}"),
        state: state.into(),
        head: "feature/x".into(),
        base: "main".into(),
        author: None,
        draft: false,
        updated_at: None,
        merged_at: None,
        labels: Vec::new(),
        review_state: None,
        checks_state: None,
        checks: None,
    }
}

#[tokio::test]
async fn each_repository_of_a_thread_shows_its_own_pull_request_even_with_the_same_number() {
    let dir = TempDir::new();
    let (core, project, other_id, _main, _other) = two_trusted(&dir).await;
    let thread = core
        .start_repo_thread(
            &project,
            start_input(&[(&project, "main"), (&other_id, "main")]),
        )
        .await
        .unwrap();
    assert!(
        core.thread_repos(&thread.id)
            .await
            .unwrap()
            .iter()
            .all(|r| r.pull_request.is_none())
    );
    core.store
        .link_pull(&thread.id, &project, &pull_of(7, "In the app", "open"))
        .unwrap();
    core.store
        .link_pull(&thread.id, &other_id, &pull_of(7, "In the library", "open"))
        .unwrap();
    core.store
        .link_pull(
            &thread.id,
            &other_id,
            &pull_of(3, "Older, merged", "merged"),
        )
        .unwrap();
    let repos = core.thread_repos(&thread.id).await.unwrap();
    let title = |id: &str| {
        repos
            .iter()
            .find(|r| r.repo_id == id)
            .and_then(|r| r.pull_request.as_ref())
            .map(|p| p.title.clone())
    };
    assert_eq!(title(&project).as_deref(), Some("In the app"));
    assert_eq!(title(&other_id).as_deref(), Some("In the library"));
    // A call scoped to the second repository links and reads in that repository.
    assert_eq!(
        crate::in_repo(Some(other_id.clone()), async { core.pull_repo(&thread.id) })
            .await
            .unwrap(),
        other_id
    );
    assert_eq!(core.pull_repo(&thread.id).unwrap(), project);
    // A diff names the repository only for a multi-repository thread.
    assert_eq!(
        core.diff_repo(&thread.id, None).unwrap().as_deref(),
        Some(project.as_str())
    );
    assert_eq!(
        core.diff_repo(&thread.id, Some(&other_id))
            .unwrap()
            .as_deref(),
        Some(other_id.as_str())
    );
}

#[tokio::test]
async fn a_watch_is_kept_per_repository_of_a_multi_repository_thread() {
    let dir = TempDir::new();
    let (core, project, other_id, _main, _other) = two_trusted(&dir).await;
    let thread = core
        .start_repo_thread(
            &project,
            start_input(&[(&project, "main"), (&other_id, "main")]),
        )
        .await
        .unwrap();
    // No repository named watches the primary repository, as every pull request call reads it.
    let primary = core.watch_pull(&thread.id, 7).unwrap();
    assert_eq!(primary.repo_id, project);
    assert_eq!(primary.number, 7);
    // The second repository's #7 is its own watch, told apart from the primary's.
    let second = crate::in_repo(Some(other_id.clone()), async {
        core.watch_pull(&thread.id, 7)
    })
    .await
    .unwrap();
    assert_eq!(second.repo_id, other_id);
    let left = |scope: Option<String>| {
        let core = core.clone();
        let id = thread.id.clone();
        async move {
            crate::in_repo(scope, async { core.thread_watches(&id) })
                .await
                .unwrap()
                .into_iter()
                .map(|watch| (watch.repo_id, watch.number))
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(left(None).await, [(project.clone(), 7)]);
    assert_eq!(left(Some(other_id.clone())).await, [(other_id.clone(), 7)]);
    // Ending one repository's watch leaves the other's.
    crate::in_repo(Some(other_id.clone()), async {
        core.unwatch_pull(&thread.id, 7)
    })
    .await
    .unwrap();
    assert_eq!(left(None).await, [(project.clone(), 7)]);
    assert!(left(Some(other_id.clone())).await.is_empty());
    // A repository that is not the thread's is not found, for a write and for a read alike.
    let refused = crate::in_repo(Some("no-such-repo".to_owned()), async {
        core.watch_pull(&thread.id, 8)
    })
    .await;
    assert!(
        matches!(refused, Err(CoreError::NotFound(_))),
        "{refused:?}"
    );
    let unread = crate::in_repo(Some("no-such-repo".to_owned()), async {
        core.thread_watches(&thread.id)
    })
    .await;
    assert!(matches!(unread, Err(CoreError::NotFound(_))), "{unread:?}");
    // An ordinary thread has one repository, its project, and no other to name.
    let plain = core
        .store
        .create_thread(crate::store::NewThread {
            project_id: project.clone(),
            title: "p".into(),
            engine: "claude".into(),
            model: None,
            cwd: path_text(&dir.path().join("main")),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    let watched = core.watch_pull(&plain, 3).unwrap();
    assert_eq!(watched.repo_id, project);
    assert_eq!(core.thread_watches(&plain).unwrap().len(), 1);
    let refused = crate::in_repo(Some(project.clone()), async { core.watch_pull(&plain, 4) }).await;
    assert!(
        matches!(refused, Err(CoreError::NotFound(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn deleting_a_repo_thread_removes_clean_worktrees_keeps_branches_and_keeps_a_dirty_one() {
    let dir = TempDir::new();
    let (core, project, other_id, main, other) = two_trusted(&dir).await;
    let thread = core
        .start_repo_thread(
            &project,
            start_input(&[(&project, "main"), (&other_id, "main")]),
        )
        .await
        .unwrap();
    let folder = core.task_folder(&thread.id).await.unwrap();
    let clean = Path::new(&thread.cwd).join(&folder.repos[0].name);
    let dirty = Path::new(&thread.cwd).join(&folder.repos[1].name);
    std::fs::write(dirty.join("notes.txt"), "mine\n").unwrap();
    core.delete_thread_and_worktrees(&thread.id, "tester")
        .await
        .unwrap();
    assert_not_found(core.store.thread(&thread.id));
    assert!(!clean.exists(), "a clean worktree is removed");
    assert!(
        dirty.join("notes.txt").exists(),
        "a dirty one is kept with its file"
    );
    assert!(
        branches(&main).contains(&folder.branch) && branches(&other).contains(&folder.branch),
        "branches stay, as for a single-repository thread"
    );
    assert!(
        Path::new(&thread.cwd).exists(),
        "the folder stays while a worktree is in it"
    );
}

#[tokio::test]
async fn a_repository_leaves_a_thread_only_when_it_is_not_primary_and_holds_nothing_to_lose() {
    let dir = TempDir::new();
    let (core, project, other_id, _main, other) = two_trusted(&dir).await;
    let thread = core
        .start_repo_thread(
            &project,
            start_input(&[(&project, "main"), (&other_id, "main")]),
        )
        .await
        .unwrap();
    let branch = core.task_folder(&thread.id).await.unwrap().branch;
    assert_invalid(
        core.remove_thread_repo(&thread.id, &project).await,
        "primary repository",
    );
    assert_not_found(core.remove_thread_repo(&thread.id, "nope").await);
    let worktree = core
        .store
        .thread_repos(&thread.id)
        .unwrap()
        .into_iter()
        .find(|r| r.repo_id == other_id)
        .map(|r| PathBuf::from(r.worktree_path))
        .unwrap();
    std::fs::write(worktree.join("wip.txt"), "unsaved\n").unwrap();
    let refused = core
        .remove_thread_repo(&thread.id, &other_id)
        .await
        .unwrap_err();
    assert!(
        refused.public_message().contains("Commit or discard"),
        "{refused:?}"
    );
    assert!(worktree.join("wip.txt").exists());
    core.store
        .link_pull(&thread.id, &other_id, &pull_of(9, "Linked", "open"))
        .unwrap();
    std::fs::remove_file(worktree.join("wip.txt")).unwrap();
    core.remove_thread_repo(&thread.id, &other_id)
        .await
        .unwrap();
    assert!(!worktree.exists());
    assert!(branches(&other).contains(&branch), "the branch is kept");
    let left = core.thread_repos(&thread.id).await.unwrap();
    assert_eq!(left.len(), 1);
    assert!(
        core.store
            .linked_pulls(&thread.id, &other_id)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn pull_repo_defaults_to_first_thread_repo_when_project_is_absent() {
    let dir = TempDir::new();
    let (core, project, repo_a_id, _main, _repo_a) = two_trusted(&dir).await;
    let repo_b_dir = repo(&dir.path().join("repo-b"));
    let repo_b = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: repo_b_dir.to_string_lossy().into_owned(),
            },
        )
        .await
        .unwrap();
    core.trust_repo(&project, &repo_b.id).await.unwrap();

    // Multi-repo thread containing only secondary repositories (not the project repo itself).
    let thread = core
        .start_repo_thread(
            &project,
            start_input(&[(&repo_a_id, "main"), (&repo_b.id, "main")]),
        )
        .await
        .unwrap();
    assert_eq!(
        core.pull_repo(&thread.id).unwrap(),
        repo_a_id,
        "pull_repo must match scoped_thread and diff_repo by falling back to thread_repos[0]"
    );
    assert_eq!(
        core.diff_repo(&thread.id, None).unwrap().as_deref(),
        Some(repo_a_id.as_str())
    );
}

#[tokio::test]
async fn create_repo_skips_project_taken_names_on_clone_dir_disk_collision() {
    let dir = TempDir::new();
    let (core, project, _other_id, _main, _other) = two_trusted(&dir).await;
    // Add an external folder named `app-2` to the project.
    let external = repo(&dir.path().join("app-2"));
    let added = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: external.to_string_lossy().into_owned(),
            },
        )
        .await
        .unwrap();
    assert_eq!(added.name, "app-2");

    // Pre-create an unrelated folder named `app` inside the clone directory to force a disk collision.
    let clone_dir = core
        .repos_view(&project)
        .await
        .unwrap()
        .clone_directory
        .unwrap();
    std::fs::create_dir_all(Path::new(&clone_dir).join("app")).unwrap();

    // Creating `app` collides with `app` on disk and must skip `app-2` (already taken in project),
    // landing on `app-3`.
    let created = core
        .create_repo(&project, orbyn_contracts::CreateRepo { name: "app".into() })
        .await
        .unwrap();
    assert_eq!(created.name, "app-3");
}
