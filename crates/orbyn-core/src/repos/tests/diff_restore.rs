use super::navigation::task_folder_navigation;
use super::*;

fn diff_paths(files: &[orbyn_contracts::FileDiff]) -> Vec<String> {
    files.iter().map(|file| file.path.clone()).collect()
}

#[tokio::test]
async fn a_diff_reads_only_the_repository_its_scope_names() {
    let dir = TempDir::new();
    let (core, project, other_id, main, other) = two_trusted(&dir).await;
    let (thread, folder) = repo_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&other_id, "other", &other)],
    );
    assert_eq!(core.store.thread(&thread).unwrap().cwd, path_text(&folder));
    assert!(
        !folder.join(".git").exists(),
        "the task folder is not a repository"
    );
    // The same path in the two repositories is changed to different bytes.
    std::fs::write(folder.join("main/a.txt"), "from the primary\n").unwrap();
    std::fs::write(folder.join("other/a.txt"), "from the second\n").unwrap();
    // No repository named is the primary one.
    let primary = core.thread_diff(&thread).await.unwrap();
    assert_eq!(diff_paths(&primary), ["a.txt"]);
    assert!(primary[0].patch.contains("from the primary"), "{primary:?}");
    // The scope names the second repository, and its diff is that repository's file.
    let second = crate::in_repo(Some(other_id.clone()), core.thread_diff(&thread))
        .await
        .unwrap();
    assert_eq!(diff_paths(&second), ["a.txt"]);
    assert!(second[0].patch.contains("from the second"), "{second:?}");
    assert!(
        !second[0].patch.contains("from the primary"),
        "the primary's bytes are not the second repository's file"
    );
    // A repository that is not the thread's is not found.
    assert!(matches!(
        crate::in_repo(Some("no-such-repo".into()), core.thread_diff(&thread)).await,
        Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_diff_of_an_untrusted_repository_is_refused() {
    use crate::source_control::git;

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
    let thread = multi_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&added.id, "other", &other)],
    );
    assert!(matches!(
        crate::in_repo(Some(added.id.clone()), core.thread_diff(&thread)).await,
        Err(CoreError::RepoUntrusted(_))
    ));
    assert!(
        core.thread_diff(&thread).await.is_ok(),
        "the trusted primary still reads"
    );
    // Turn totals sum only the trusted repository and name the untrusted one as skipped.
    let index = dir.path().join("checkpoint-index");
    let start = git::snapshot(&main, None, &index).await.unwrap();
    std::fs::write(main.join("trusted.txt"), "trusted\n").unwrap();
    let end = git::snapshot(&main, None, &index).await.unwrap();
    core.store
        .add_repository_checkpoint(&thread, "run", &project, &start)
        .unwrap();
    core.store
        .finish_repository_checkpoint("run", &project, &end)
        .unwrap();
    core.store.add_checkpoint(&thread, "run", &start).unwrap();
    core.store.finish_checkpoint("run", &end).unwrap();
    let totals = core.thread_turn_totals(&thread).await.unwrap();
    assert_eq!(totals.len(), 1);
    assert_eq!((totals[0].files, totals[0].skipped), (1, 1));
    // A thread whose repositories are all untrusted has no readable totals.
    let only_untrusted = multi_thread(&core, &project, &[(&added.id, "other", &other)]);
    core.store
        .add_checkpoint(&only_untrusted, "run-untrusted", &start)
        .unwrap();
    core.store.finish_checkpoint("run-untrusted", &end).unwrap();
    assert!(
        core.thread_turn_totals(&only_untrusted)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_turn_diff_reads_the_checkpoint_in_the_repository_its_scope_names() {
    use crate::source_control::git;

    let dir = TempDir::new();
    let (core, project, other_id, main, other) = two_trusted(&dir).await;
    let (thread, folder) = repo_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&other_id, "other", &other)],
    );
    let index = dir.path().join("checkpoint-index");
    // A checkpoint of the primary repository, read with no repository named. Capture keeps the repository's own
    // ends, and the run's row keeps the first repository's, which is this one.
    let primary_start = git::snapshot(&folder.join("main"), None, &index)
        .await
        .unwrap();
    std::fs::write(folder.join("main/primary.txt"), "primary\n").unwrap();
    let primary_end = git::snapshot(&folder.join("main"), None, &index)
        .await
        .unwrap();
    core.store
        .add_repository_checkpoint(&thread, "run-primary", &project, &primary_start)
        .unwrap();
    core.store
        .finish_repository_checkpoint("run-primary", &project, &primary_end)
        .unwrap();
    core.store
        .add_checkpoint(&thread, "run-primary", &primary_start)
        .unwrap();
    core.store
        .finish_checkpoint("run-primary", &primary_end)
        .unwrap();
    let files = core.turn_diff(&thread, "run-primary").await.unwrap();
    assert_eq!(diff_paths(&files), ["primary.txt"]);
    // A checkpoint of the second repository, read through its scope. The run's own row still holds the first
    // repository's ends, so a read in the second repository has to take its own row.
    let second_start = git::snapshot(&folder.join("other"), None, &index)
        .await
        .unwrap();
    std::fs::write(folder.join("other/second.txt"), "second\n").unwrap();
    let second_end = git::snapshot(&folder.join("other"), None, &index)
        .await
        .unwrap();
    core.store
        .add_repository_checkpoint(&thread, "run-second", &other_id, &second_start)
        .unwrap();
    core.store
        .finish_repository_checkpoint("run-second", &other_id, &second_end)
        .unwrap();
    core.store
        .add_repository_checkpoint(&thread, "run-second", &project, &primary_start)
        .unwrap();
    core.store
        .finish_repository_checkpoint("run-second", &project, &primary_end)
        .unwrap();
    core.store
        .add_checkpoint(&thread, "run-second", &primary_start)
        .unwrap();
    core.store
        .finish_checkpoint("run-second", &primary_end)
        .unwrap();
    let files = crate::in_repo(Some(other_id), core.turn_diff(&thread, "run-second"))
        .await
        .unwrap();
    assert_eq!(diff_paths(&files), ["second.txt"]);
    // Turn totals sum every trusted repository's checkpoint for the run. A repository with no checkpoint
    // for that run is named as skipped instead of counting as no changes.
    let totals = core.thread_turn_totals(&thread).await.unwrap();
    let totals_for = |run: &str| totals.iter().find(|row| row.run_id == run).unwrap();
    let primary = totals_for("run-primary");
    assert_eq!(
        (
            primary.files,
            primary.skipped,
            primary.added,
            primary.removed
        ),
        (1, 1, 1, 0)
    );
    let both = totals_for("run-second");
    assert_eq!(
        (both.files, both.skipped, both.added, both.removed),
        (2, 0, 2, 0)
    );
}

/// A run with a checkpoint in each of a two-repository thread's worktrees, taken before either one changed.
async fn seed_restore_checkpoints(
    core: &Core,
    thread: &str,
    project: &str,
    other_id: &str,
    folder: &Path,
    run: &str,
    index: &Path,
) {
    for (repo_id, worktree) in [
        (project, folder.join("main")),
        (other_id, folder.join("other")),
    ] {
        let start = crate::source_control::git::snapshot(&worktree, None, index)
            .await
            .unwrap();
        core.store
            .add_repository_checkpoint(thread, run, repo_id, &start)
            .unwrap();
    }
}

/// A live thread in `project` whose folder is `cwd`: someone else's work in one of the folders a restore reads.
fn neighbor(core: &Core, project: &str, cwd: &Path) -> String {
    core.store
        .create_thread(NewThread {
            project_id: project.to_owned(),
            title: "neighbor".into(),
            engine: "codex".into(),
            model: None,
            cwd: path_text(cwd),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id
}

/// A restore moves every trusted worktree of a multi-repository thread, so it is refused while another live thread
/// works in any one of them. The thread's own folder is the task folder here, so checking only that folder would
/// move a repository another thread is working in.
#[tokio::test]
async fn a_restore_moves_no_worktree_another_live_thread_is_working_in() {
    let dir = TempDir::new();
    let (core, project, other_id, main, other) = two_trusted(&dir).await;
    let (thread, folder) = repo_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&other_id, "other", &other)],
    );
    let run = "run-shared-root";
    let index = dir.path().join("restore-index");
    seed_restore_checkpoints(&core, &thread, &project, &other_id, &folder, run, &index).await;
    // Another live thread works in the second repository's worktree, with a file of its own there. A file only the
    // first worktree has makes a partial restore observable: the refusal must come before either worktree moves.
    let _neighbor = neighbor(&core, &project, &folder.join("other"));
    std::fs::write(folder.join("other/theirs.txt"), "theirs\n").unwrap();
    std::fs::write(folder.join("main/kept.txt"), "kept\n").unwrap();
    let error = core
        .restore_workspace(
            &thread,
            &RestoreWorkspace {
                run_id: run.into(),
                point: RestorePoint::Start,
            },
            "tester",
        )
        .await
        .expect_err("a restore must not move a worktree another live thread is working in");
    assert!(matches!(error, CoreError::SharedDirectory(_)), "{error:?}");
    assert_eq!(
        std::fs::read_to_string(folder.join("other/theirs.txt")).unwrap(),
        "theirs\n",
        "no worktree was moved"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("main/kept.txt")).unwrap(),
        "kept\n",
        "the first worktree was not moved before the refusal"
    );
}

/// The thread's own folder is checked as well: a multi-repository thread's folder is a task folder another live
/// thread can be working in, though a restore never writes it.
#[tokio::test]
async fn a_restore_is_refused_while_another_live_thread_works_in_the_threads_folder() {
    let dir = TempDir::new();
    let (core, project, other_id, main, other) = two_trusted(&dir).await;
    let (thread, folder) = repo_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&other_id, "other", &other)],
    );
    let run = "run-shared-folder";
    let index = dir.path().join("restore-index");
    seed_restore_checkpoints(&core, &thread, &project, &other_id, &folder, run, &index).await;
    let stored = core.store.thread(&thread).unwrap();
    let _neighbor = neighbor(&core, &project, Path::new(&stored.cwd));
    std::fs::write(folder.join("theirs.txt"), "theirs\n").unwrap();
    // A file only the first worktree has shows the refusal came before any worktree moved.
    std::fs::write(folder.join("main/kept.txt"), "kept\n").unwrap();
    let error = core
        .restore_workspace(
            &thread,
            &RestoreWorkspace {
                run_id: run.into(),
                point: RestorePoint::Start,
            },
            "tester",
        )
        .await
        .expect_err(
            "a restore must not move files while another live thread works in the thread's folder",
        );
    assert!(matches!(error, CoreError::SharedDirectory(_)), "{error:?}");
    assert_eq!(
        std::fs::read_to_string(folder.join("theirs.txt")).unwrap(),
        "theirs\n",
        "no worktree was moved"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("main/kept.txt")).unwrap(),
        "kept\n",
        "the first worktree was not moved before the refusal"
    );
}

#[tokio::test]
async fn commits_and_commit_diffs_read_the_repository_its_scope_names() {
    let dir = TempDir::new();
    let (core, project, other_id, main, other) = two_trusted(&dir).await;
    let thread = multi_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&other_id, "other", &other)],
    );
    // The stored folder is not a repository; the default repository is the primary one.
    assert_eq!(
        core.thread_commits(&thread).await.unwrap()[0].subject,
        "first"
    );
    let commits = crate::in_repo(Some(other_id.clone()), core.thread_commits(&thread))
        .await
        .unwrap();
    assert_eq!(commits[0].subject, "other");
    // A commit diff runs in the repository that has the commit.
    let files = crate::in_repo(
        Some(other_id.clone()),
        core.commit_diff(&thread, &commits[0].sha),
    )
    .await
    .unwrap();
    assert_eq!(diff_paths(&files), ["a.txt"]);
    // A branch comparison reads the named repository's branch.
    run_git(&other, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(other.join("feature.txt"), "feature\n").unwrap();
    run_git(&other, &["add", "."]);
    run_git(&other, &["commit", "-q", "-m", "feature"]);
    let files = crate::in_repo(Some(other_id), core.branch_diff(&thread, "main"))
        .await
        .unwrap();
    assert!(
        diff_paths(&files).contains(&"feature.txt".to_owned()),
        "{files:?}"
    );
}

#[tokio::test]
async fn the_first_repository_is_the_primary_even_when_it_is_not_the_project() {
    let dir = TempDir::new();
    let (core, project, other_id, main, other) = two_trusted(&dir).await;
    // A thread need not work in the project's own folder: its first stored repository is the primary one.
    let thread = multi_thread(
        &core,
        &project,
        &[(&other_id, "other", &other), (&project, "main", &main)],
    );
    assert_eq!(
        core.diff_repo(&thread, None).unwrap().as_deref(),
        Some(other_id.as_str()),
        "the label names the repository the read uses"
    );
    assert_eq!(core.scoped_thread(&thread).unwrap().cwd, path_text(&other));
    std::fs::write(other.join("second.txt"), "second\n").unwrap();
    let files = core.thread_diff(&thread).await.unwrap();
    assert_eq!(diff_paths(&files), ["second.txt"]);
}

#[tokio::test]
async fn a_file_restore_stays_in_the_engine_folder_of_a_repository_thread() {
    let dir = TempDir::new();
    let (core, project, other_id, main, other) = two_trusted(&dir).await;
    let (thread, folder) = repo_thread(
        &core,
        &project,
        &[(&project, "main", &main), (&other_id, "other", &other)],
    );
    // The engine writes in the task folder, so a restore of its files is relative to it; only the reads
    // resolve one repository's worktree.
    assert_eq!(core.idle_thread(&thread).unwrap().cwd, path_text(&folder));
    assert_eq!(
        core.scoped_thread(&thread).unwrap().cwd,
        path_text(&folder.join("main"))
    );
}

/// Two repositories whose folders differ only by case get two different folders in the task folder, so a task-folder
/// reference names one repository (on macOS and Windows `Notes` and `notes` would be one folder).
#[tokio::test]
async fn repositories_whose_names_differ_only_by_case_get_distinct_folders() {
    let dir = TempDir::new();
    let core = core(&dir, true).await;
    let upper = repo(&dir.path().join("a").join("Notes"));
    let lower = repo(&dir.path().join("b").join("notes"));
    let project = core.add_project(&path_text(&upper)).await.unwrap().id;
    core.store.trust_project(&project, "user").unwrap();
    let added = core
        .add_repo_folder(
            &project,
            AddRepoFolder {
                path: path_text(&lower),
            },
        )
        .await
        .unwrap();
    core.trust_repo(&project, &added.id).await.unwrap();
    let thread = core
        .start_repo_thread(
            &project,
            start_input(&[(&project, "main"), (&added.id, "main")]),
        )
        .await
        .unwrap();
    let folder = core.task_folder(&thread.id).await.unwrap();
    let names: Vec<String> = folder.repos.iter().map(|r| r.name.to_lowercase()).collect();
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1], "folders differ beyond case: {names:?}");
    // The reference to the second repository's folder resolves in the second repository, never the first.
    let link = format!("{}/a.txt", folder.repos[1].name);
    std::fs::write(
        Path::new(&thread.cwd)
            .join(&folder.repos[1].name)
            .join("a.txt"),
        "second\n",
    )
    .unwrap();
    let resolved = core
        .resolve_thread_path(&thread.id, &task_folder_navigation(&thread.cwd, &link))
        .await
        .unwrap();
    assert_eq!(resolved.repo_id.as_deref(), Some(added.id.as_str()));
}
