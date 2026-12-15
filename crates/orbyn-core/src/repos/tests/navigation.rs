use super::*;

/// A navigation request for one repository of a multi-repository thread. Which repository is the
/// scope's question: a route sets it with `in_repo`, so the body's own `repo_id` is not read here.
fn navigation(cwd: &str, path: &str, repo_id: Option<&str>) -> orbyn_contracts::ResolveThreadPath {
    orbyn_contracts::ResolveThreadPath {
        path: path.to_owned(),
        basis: orbyn_contracts::ThreadPathBasis::Repository,
        cwd: cwd.to_owned(),
        repo_id: repo_id.map(str::to_owned),
    }
}

/// A navigation request for a reference the engine wrote relative to its task folder, as a message link is.
pub(super) fn task_folder_navigation(cwd: &str, path: &str) -> orbyn_contracts::ResolveThreadPath {
    orbyn_contracts::ResolveThreadPath {
        basis: orbyn_contracts::ThreadPathBasis::Thread,
        ..navigation(cwd, path, None)
    }
}

/// A task-folder reference names its repository by the folder the worktree sits in, so the coordinates are
/// that repository's and the answer says which one it is (issue #1581).
#[tokio::test]
async fn a_task_folder_reference_resolves_in_the_repository_its_first_segment_names() {
    let dir = TempDir::new();
    let (core, project, other_id, _main, _other) = two_trusted(&dir).await;
    let thread = core
        .start_repo_thread(
            &project,
            start_input(&[(&project, "main"), (&other_id, "main")]),
        )
        .await
        .unwrap();
    let folder = core.task_folder(&thread.id).await.unwrap();
    let primary = Path::new(&thread.cwd).join(&folder.repos[0].name);
    let second = Path::new(&thread.cwd).join(&folder.repos[1].name);
    // One name with different bytes in each repository, so the answer says whose file it resolved.
    std::fs::write(primary.join("note.txt"), "primary\n").unwrap();
    std::fs::write(second.join("note.txt"), "other\n").unwrap();
    assert_ne!(folder.repos[0].name, folder.repos[1].name);
    let second_link = format!("{}/note.txt", folder.repos[1].name);
    let resolved = core
        .resolve_thread_path(
            &thread.id,
            &task_folder_navigation(&thread.cwd, &second_link),
        )
        .await
        .unwrap();
    assert_eq!(resolved.checkout_path.as_deref(), Some("note.txt"));
    assert_eq!(resolved.repository_path.as_deref(), Some("note.txt"));
    assert_eq!(
        resolved.repo_id.as_deref(),
        Some(other_id.as_str()),
        "the answer names the repository the coordinates are in"
    );
    assert_eq!(
        resolved.cwd, thread.cwd,
        "the fence is still the task folder"
    );
    // The primary's own folder name is its file, and the answer names the primary repository.
    let first_link = format!("{}/note.txt", folder.repos[0].name);
    let own = core
        .resolve_thread_path(
            &thread.id,
            &task_folder_navigation(&thread.cwd, &first_link),
        )
        .await
        .unwrap();
    assert_eq!(own.checkout_path.as_deref(), Some("note.txt"));
    assert_eq!(own.repo_id.as_deref(), Some(project.as_str()));
    // A path under no repository's folder keeps its older meaning: the primary repository's worktree.
    let plain = core
        .resolve_thread_path(&thread.id, &task_folder_navigation(&thread.cwd, "note.txt"))
        .await
        .unwrap();
    assert_eq!(plain.checkout_path.as_deref(), Some("note.txt"));
    assert_eq!(plain.repo_id.as_deref(), Some(project.as_str()));
}

/// A reference may spell out the folder it is relative to (`./planner/note.txt`), and once its first segment
/// names a repository the rest is relative to that repository's worktree, so a folder there that repeats the
/// checkout's own name is a real folder and is not stripped a second time.
#[tokio::test]
async fn a_task_folder_reference_keeps_its_path_after_the_repository_prefix() {
    let dir = TempDir::new();
    let (core, project, other_id, _main, _other) = two_trusted(&dir).await;
    let thread = core
        .start_repo_thread(
            &project,
            start_input(&[(&project, "main"), (&other_id, "main")]),
        )
        .await
        .unwrap();
    let folder = core.task_folder(&thread.id).await.unwrap();
    let name = folder.repos[1].name.clone();
    let second = Path::new(&thread.cwd).join(&name);
    // A folder inside that checkout repeating its own name, with a same-named file at the root as well, so a
    // second repeated-workspace strip would answer the root file instead of the nested one.
    std::fs::create_dir_all(second.join(&name)).unwrap();
    std::fs::write(second.join(&name).join("note.txt"), "nested\n").unwrap();
    std::fs::write(second.join("note.txt"), "root\n").unwrap();
    // A leading `./` still names the repository.
    let dotted = format!("./{name}/note.txt");
    let resolved = core
        .resolve_thread_path(&thread.id, &task_folder_navigation(&thread.cwd, &dotted))
        .await
        .unwrap();
    assert_eq!(
        resolved.repo_id.as_deref(),
        Some(other_id.as_str()),
        "the `./` is not the first segment"
    );
    assert_eq!(resolved.checkout_path.as_deref(), Some("note.txt"));
    // `planner/planner/note.txt` is the `planner` folder inside the `planner` checkout, never the root file.
    let nested = format!("{name}/{name}/note.txt");
    let resolved = core
        .resolve_thread_path(&thread.id, &task_folder_navigation(&thread.cwd, &nested))
        .await
        .unwrap();
    assert_eq!(resolved.repo_id.as_deref(), Some(other_id.as_str()));
    assert_eq!(
        resolved.checkout_path.as_deref(),
        Some(format!("{name}/note.txt").as_str())
    );
}

#[tokio::test]
async fn navigation_coordinates_are_resolved_in_the_repository_its_scope_names() {
    use orbyn_contracts::ResolveThreadPath;

    let dir = TempDir::new();
    let (core, project, other_id, _main, _other) = two_trusted(&dir).await;
    let thread = core
        .start_repo_thread(
            &project,
            start_input(&[(&project, "main"), (&other_id, "main")]),
        )
        .await
        .unwrap();
    let folder = core.task_folder(&thread.id).await.unwrap();
    let primary = Path::new(&thread.cwd).join(&folder.repos[0].name);
    let second = Path::new(&thread.cwd).join(&folder.repos[1].name);
    // A file of each repository, so the answer says which worktree the path was resolved in.
    std::fs::write(primary.join("primary.txt"), "primary\n").unwrap();
    std::fs::write(second.join("second.txt"), "second\n").unwrap();
    // No repository named is the primary one, and the answer's cwd stays the thread's own folder.
    let resolved = core
        .resolve_thread_path(&thread.id, &navigation(&thread.cwd, "primary.txt", None))
        .await
        .unwrap();
    assert_eq!(resolved.cwd, thread.cwd);
    assert_eq!(resolved.checkout_path.as_deref(), Some("primary.txt"));
    assert_eq!(resolved.repository_path.as_deref(), Some("primary.txt"));
    // The second repository's file is not in the primary one; it resolves when the scope names it.
    let unresolved = core
        .resolve_thread_path(&thread.id, &navigation(&thread.cwd, "second.txt", None))
        .await
        .unwrap();
    assert_eq!(unresolved.checkout_path, None);
    let resolved = crate::in_repo(
        Some(other_id.clone()),
        core.resolve_thread_path(
            &thread.id,
            &navigation(&thread.cwd, "second.txt", Some(&other_id)),
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        resolved.cwd, thread.cwd,
        "the task folder is still what the caller fenced against"
    );
    assert_eq!(resolved.checkout_path.as_deref(), Some("second.txt"));
    assert_eq!(resolved.repository_path.as_deref(), Some("second.txt"));
    // A repository that is not the thread's is not found.
    assert!(matches!(
        crate::in_repo(
            Some("no-such-repo".into()),
            core.resolve_thread_path(
                &thread.id,
                &navigation(&thread.cwd, "primary.txt", Some("no-such-repo")),
            ),
        )
        .await,
        Err(CoreError::NotFound(_))
    ));
    // The fence is the thread's stored folder, not a worktree inside it.
    let moved = ResolveThreadPath {
        cwd: path_text(&primary),
        ..navigation(&thread.cwd, "primary.txt", None)
    };
    assert!(matches!(
        core.resolve_thread_path(&thread.id, &moved).await,
        Err(CoreError::StaleOwner)
    ));
}

#[tokio::test]
async fn navigation_coordinates_of_an_untrusted_repository_are_refused() {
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
    assert!(!added.trusted);
    // A task folder over both, as a started thread has, without the start's trust check.
    let thread = multi_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&added.id, "other", &other)],
    );
    let stored = core.store.thread(&thread).unwrap();
    let request = navigation(&stored.cwd, "a.txt", None);
    // The trusted primary still resolves; the untrusted repository is refused before it is read.
    assert_eq!(
        core.resolve_thread_path(&thread, &request)
            .await
            .unwrap()
            .checkout_path
            .as_deref(),
        Some("a.txt")
    );
    assert!(matches!(
        crate::in_repo(
            Some(added.id.clone()),
            core.resolve_thread_path(&thread, &request)
        )
        .await,
        Err(CoreError::RepoUntrusted(_))
    ));
    // A task-folder reference that names the untrusted repository's folder is refused the same way.
    let name = core
        .store
        .thread_repos(&thread)
        .unwrap()
        .into_iter()
        .find(|record| record.repo_id == added.id)
        .unwrap()
        .name;
    assert!(matches!(
        core.resolve_thread_path(
            &thread,
            &task_folder_navigation(&stored.cwd, &format!("{name}/a.txt"))
        )
        .await,
        Err(CoreError::RepoUntrusted(_))
    ));
}
