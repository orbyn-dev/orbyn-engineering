use super::*;

#[test]
fn ssh_urls_have_an_https_form_and_others_do_not() {
    assert_eq!(
        https_url("git@github.com:a/b.git").as_deref(),
        Some("https://github.com/a/b.git")
    );
    assert_eq!(
        https_url("ssh://git@host.io:2222/a/b.git").as_deref(),
        Some("https://host.io/a/b.git")
    );
    assert_eq!(https_url("https://github.com/a/b.git"), None);
    assert_eq!(https_url("/tmp/repo"), None);
    assert!(ssh_refused("git@x: Permission denied (publickey)."));
    assert!(!ssh_refused("repository not found"));
}

#[tokio::test]
async fn a_new_project_can_start_with_a_readme_and_first_commit() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("Notes", true, None).await.unwrap();
    let path = Path::new(&project.path);
    assert_eq!(
        std::fs::read_to_string(path.join("README.md")).unwrap(),
        "# Notes\n"
    );
}

#[tokio::test]
async fn the_readme_first_commit_is_recorded_as_the_persons() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("Notes", true, None).await.unwrap();
    let path = Path::new(&project.path);
    let recorded = core.store.crew_person_commits(&project.id).unwrap();
    match git(path, &["rev-parse", "--verify", "HEAD"]).await {
        // Git had an identity to make the commit, so the app must have recorded exactly that commit: the one it
        // made on the person's action, holding nothing but the README it wrote.
        Ok(head) => {
            let head = text(&head);
            assert_eq!(recorded.as_slice(), std::slice::from_ref(&head));
            assert_eq!(
                text(
                    &git(path, &["show", "--name-only", "--format=", &head])
                        .await
                        .unwrap()
                ),
                "README.md",
                "the recorded commit is the README commit, not later work"
            );
            let audits: i64 = core
                .store
                .reader()
                .query_row(
                    "SELECT COUNT(*) FROM audit_events WHERE action = 'crew.person_commit' AND target = ?1",
                    [&head],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(audits, 1, "one audit row, in the same transaction");
        }
        // No Git identity: the app makes no commit, so nothing may be recorded for one.
        Err(_) => assert!(
            recorded.is_empty(),
            "a project without a commit records no person commit: {recorded:?}"
        ),
    }
}

#[tokio::test]
async fn a_project_with_no_readme_records_no_person_commit() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let project = core.new_project("Plain", false, None).await.unwrap();
    assert!(
        core.store
            .crew_person_commits(&project.id)
            .unwrap()
            .is_empty()
    );
    let audits: i64 = core
        .store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM audit_events WHERE action = 'crew.person_commit'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audits, 0);
}

#[tokio::test]
async fn init_git_makes_the_folder_a_repository_without_a_commit() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let folder = dir.path().join("plain");
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::write(folder.join("a.txt"), "one\n").unwrap();
    std::fs::write(folder.join("src/b.txt"), "two\n").unwrap();
    let project = core.add_project(folder.to_str().unwrap()).await.unwrap();
    assert!(!project.is_git);
    core.store.trust_project(&project.id, "user").unwrap();
    let before = snapshot(&folder);
    let project = core.init_project_git(&project.id).await.unwrap();
    assert!(project.is_git);
    assert!(project.trusted);
    assert!(core.store.project(&project.id).unwrap().is_git);
    let after = snapshot(&folder);
    for (path, bytes) in &before {
        assert_eq!(after.get(path), Some(bytes), "{} changed", path.display());
    }
    let added: Vec<&PathBuf> = after
        .keys()
        .filter(|path| !before.contains_key(*path))
        .collect();
    assert!(!added.is_empty(), "the repository has metadata");
    assert!(
        added
            .iter()
            .all(|path| path.strip_prefix(&folder).unwrap().starts_with(".git")),
        "only .git is new: {added:?}"
    );
    assert_eq!(
        text(&git(&folder, &["branch", "--show-current"]).await.unwrap()),
        "main",
        "the same default branch as a created project"
    );
    // No HEAD is the whole claim; Git's own words for a missing revision vary by version.
    assert!(
        matches!(
            git(&folder, &["rev-parse", "--verify", "HEAD"]).await,
            Err(CoreError::Git(_))
        ),
        "no commit is invented"
    );
}

#[tokio::test]
async fn init_git_refuses_an_untrusted_folder() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let folder = dir.path().join("plain");
    std::fs::create_dir_all(&folder).unwrap();
    let project = core.add_project(folder.to_str().unwrap()).await.unwrap();
    let before = snapshot(&folder);
    match core.init_project_git(&project.id).await {
        Err(CoreError::FolderUntrustedInit) => {}
        other => panic!("{other:?}"),
    }
    assert!(!folder.join(".git").exists());
    assert_eq!(snapshot(&folder), before);
    assert!(!core.store.project(&project.id).unwrap().is_git);
}

#[tokio::test]
async fn init_git_refuses_a_folder_that_is_already_a_repository() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let source = source_repo(&dir.path().join("mine"));
    let project = core.add_project(source.to_str().unwrap()).await.unwrap();
    assert!(project.is_git);
    core.store.trust_project(&project.id, "user").unwrap();
    let before = snapshot(&source);
    match core.init_project_git(&project.id).await {
        Err(CoreError::Invalid(message)) => {
            assert_eq!(message, "This project is already a Git repository.");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(snapshot(&source), before);
}

#[tokio::test]
async fn init_git_refuses_a_folder_that_is_gone() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let folder = dir.path().join("plain");
    std::fs::create_dir_all(&folder).unwrap();
    let project = core.add_project(folder.to_str().unwrap()).await.unwrap();
    core.store.trust_project(&project.id, "user").unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    match core.init_project_git(&project.id).await {
        Err(CoreError::Invalid(message)) => assert_eq!(message, "The project's folder is gone."),
        other => panic!("{other:?}"),
    }
    assert!(!core.store.project(&project.id).unwrap().is_git);
}

#[cfg(unix)]
#[tokio::test]
async fn init_git_refuses_a_folder_swapped_for_a_symlink() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let folder = dir.path().join("plain");
    std::fs::create_dir_all(&folder).unwrap();
    let project = core.add_project(folder.to_str().unwrap()).await.unwrap();
    core.store.trust_project(&project.id, "user").unwrap();
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
    match core.init_project_git(&project.id).await {
        Err(CoreError::Invalid(message)) => {
            assert_eq!(message, "The project's folder has moved.");
        }
        other => panic!("{other:?}"),
    }
    assert!(!elsewhere.join(".git").exists());
    assert!(!core.store.project(&project.id).unwrap().is_git);
}

#[tokio::test]
async fn init_git_refuses_a_folder_inside_a_repository_made_later() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let outer = dir.path().join("outer");
    let folder = outer.join("plain");
    std::fs::create_dir_all(&folder).unwrap();
    let project = core.add_project(folder.to_str().unwrap()).await.unwrap();
    assert!(!project.is_git);
    core.store.trust_project(&project.id, "user").unwrap();
    run_git(&outer, &["init", "-q", "-b", "main"]);
    match core.init_project_git(&project.id).await {
        Err(CoreError::Invalid(message)) => {
            assert_eq!(message, "This project is already a Git repository.");
        }
        other => panic!("{other:?}"),
    }
    assert!(!folder.join(".git").exists(), "no nested repository");
}

#[tokio::test]
async fn a_background_clone_finishes_and_a_failed_one_can_retry() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let source = source_repo(&dir.path().join("upstream"));
    let job = core
        .start_clone(source.to_str().unwrap(), None, None)
        .unwrap();
    let finished = until_settled(&core, &job.id).await;
    assert_eq!(finished.state, CloneState::Done);
    assert!(finished.project.is_some());

    let missing = dir.path().join("later");
    let job = core
        .start_clone(missing.to_str().unwrap(), None, None)
        .unwrap();
    let failed = until_settled(&core, &job.id).await;
    assert_eq!(failed.state, CloneState::Failed);
    assert!(failed.error.is_some());
    source_repo(&missing);
    core.retry_clone(&job.id).unwrap();
    assert_eq!(until_settled(&core, &job.id).await.state, CloneState::Done);
    assert_eq!(
        refused_invalid(core.retry_clone(&job.id), "finished clone retry"),
        "This clone cannot be retried.",
        "a finished clone stays finished"
    );
    assert_eq!(
        refused_invalid(core.cancel_clone(&job.id), "finished clone cancel"),
        "This clone is not running."
    );
}

async fn until_settled(core: &Arc<Core>, id: &str) -> CloneJob {
    for _ in 0..2000 {
        let job = core.clones.job(id).unwrap();
        if job.state != CloneState::Running {
            return job;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("the clone never finished");
}
