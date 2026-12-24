use super::*;

#[tokio::test]
async fn worktrees_list_the_primary_first_with_branch_threads_and_flags() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, root) = project(&core, &dir, "app").await;
    let main_thread = thread_in(&core, &project, None).await;
    let feature_thread = thread_in(&core, &project, Some("feature")).await;
    let wt = root.with_file_name("app-wt");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &wt.join("loose").to_string_lossy(),
        ],
    );
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/locked",
            &wt.join("locked").to_string_lossy(),
        ],
    );
    run_git(
        &root,
        &["worktree", "lock", &wt.join("locked").to_string_lossy()],
    );
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/gone",
            &wt.join("gone").to_string_lossy(),
        ],
    );
    std::fs::remove_dir_all(wt.join("gone")).unwrap();

    let listed = core
        .explorer_worktrees(&project.id, None, false)
        .await
        .unwrap();
    assert!(listed.git);
    let by = |name: &str| {
        listed
            .worktrees
            .iter()
            .find(|worktree| worktree.name == name)
            .unwrap_or_else(|| panic!("no worktree {name}"))
    };
    let main = &listed.worktrees[0];
    assert!(main.is_main && main.branch.as_deref() == Some("main") && !main.read_only);
    assert_eq!(main.head.len(), 7);
    assert_eq!(main.threads.len(), 1);
    assert_eq!(main.threads[0].id, main_thread.id);
    assert_eq!(by("feature").threads[0].id, feature_thread.id);
    assert_eq!(by("feature").threads[0].title, "work feature");
    assert_eq!(by("feature").branch.as_deref(), Some("feat/feature"));
    assert!(!by("feature").is_main);
    assert!(by("loose").detached && by("loose").branch.is_none());
    assert_eq!(
        by("locked").read_only_reason,
        Some(ExplorerReadOnlyReason::Locked)
    );
    assert!(by("locked").read_only);
    assert_eq!(
        by("gone").read_only_reason,
        Some(ExplorerReadOnlyReason::Missing)
    );
    // Ids are stable and distinct, and say nothing the path does not.
    let ids: std::collections::BTreeSet<_> =
        listed.worktrees.iter().map(|w| w.id.clone()).collect();
    assert_eq!(ids.len(), listed.worktrees.len());
    assert!(listed.worktrees.iter().all(|w| well_formed(&w.id)));
}

#[tokio::test]
async fn a_worktree_another_thread_runs_in_is_read_only_for_the_asking_thread() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, _) = project(&core, &dir, "app").await;
    let main_thread = thread_in(&core, &project, None).await;
    let feature = thread_in(&core, &project, Some("feature")).await;
    core.store
        .admit_run(Admission {
            thread_id: &feature.id,
            prompt: "go",
            actor: "test",
        })
        .unwrap();
    let state = |listed: &orbyn_contracts::ExplorerWorktrees| {
        let worktree = listed
            .worktrees
            .iter()
            .find(|w| w.name == "feature")
            .unwrap();
        (worktree.read_only_reason, worktree.threads[0].running)
    };
    let alone = core
        .explorer_worktrees(&project.id, None, false)
        .await
        .unwrap();
    assert_eq!(state(&alone), (None, true));
    let from_main = core
        .explorer_worktrees(&project.id, Some(&main_thread.id), false)
        .await
        .unwrap();
    assert_eq!(
        state(&from_main),
        (Some(ExplorerReadOnlyReason::OtherSession), true)
    );
    let from_owner = core
        .explorer_worktrees(&project.id, Some(&feature.id), false)
        .await
        .unwrap();
    assert_eq!(state(&from_owner), (None, true));
    refused(
        core.explorer_worktrees(&project.id, Some("nope"), false)
            .await,
    );
}

#[tokio::test]
async fn a_missing_worktree_is_listed_read_only_and_cannot_be_browsed() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, root) = project(&core, &dir, "app").await;
    let gone = root.with_file_name("app-wt").join("gone");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/gone",
            &gone.to_string_lossy(),
        ],
    );
    let locked = root.with_file_name("app-wt").join("locked");
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/locked",
            &locked.to_string_lossy(),
        ],
    );
    run_git(&root, &["worktree", "lock", &locked.to_string_lossy()]);
    // Gone before anything lists it: a status read running in a worktree would hold the
    // folder open on Windows.
    let gone_id = worktree_id(&plain(&gone));
    let spelled = plain(&gone);
    std::fs::remove_dir_all(&gone).unwrap();
    // The id and the spelling it comes from do not change when the folder goes.
    assert_eq!(plain(&gone), spelled);
    assert_eq!(worktree_id(&plain(&gone)), gone_id);
    let listed = core
        .explorer_worktrees(&project.id, None, false)
        .await
        .unwrap();
    let id_of = |name: &str| {
        if name == "gone" {
            return gone_id.clone();
        }
        listed
            .worktrees
            .iter()
            .find(|w| w.name == name)
            .unwrap()
            .id
            .clone()
    };
    assert!(
        listed
            .worktrees
            .iter()
            .any(|w| w.id == gone_id && w.read_only_reason == Some(ExplorerReadOnlyReason::Missing))
    );
    assert!(matches!(
        core.explorer_tree(&project.id, &id_of("gone"), "", "", false)
            .await,
        Err(CoreError::NotFound(_))
    ));
    // A locked one can be read, and says it is read-only.
    let tree = core
        .explorer_tree(&project.id, &id_of("locked"), "", "", false)
        .await
        .unwrap();
    assert!(tree.read_only);
    let file = core
        .explorer_file(&project.id, &id_of("locked"), "a.txt")
        .await
        .unwrap();
    assert!(file.read_only);
}

#[tokio::test]
async fn a_folder_outside_git_has_one_worktree_and_no_letters() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let plain_dir = dir.path().join("work/plain");
    write(&plain_dir.join("notes.txt"), "hello\n");
    let project = core
        .add_project(&plain_dir.to_string_lossy())
        .await
        .unwrap();
    let project = core.store.trust_project(&project.id, "test").unwrap();
    assert!(!project.is_git);
    let listed = core
        .explorer_worktrees(&project.id, None, false)
        .await
        .unwrap();
    assert!(!listed.git);
    assert_eq!(listed.worktrees.len(), 1);
    let only = &listed.worktrees[0];
    assert!(only.is_main && only.branch.is_none() && only.dirty.is_none());
    let top = core
        .explorer_tree(&project.id, &only.id, "", "", false)
        .await
        .unwrap();
    assert_eq!(top.changes, ExplorerChanges::Unavailable);
    assert_eq!(names(&top.entries), ["notes.txt"]);
    let file = core
        .explorer_file(&project.id, &only.id, "notes.txt")
        .await
        .unwrap();
    assert_eq!(file.content, "hello\n");
}

#[tokio::test]
async fn scheduled_checkout_refuses_a_locked_detached_or_rebound_branch() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, root) = project(&core, &dir, "app").await;
    let thread = thread_in(&core, &project, Some("feature")).await;
    let saved = thread.worktree.unwrap();
    let path = Path::new(&saved.path);
    let check = || core.verify_linked_checkout(&project.id, path, &saved.branch);
    check().await.unwrap();

    run_git(&root, &["worktree", "lock", &saved.path]);
    assert!(matches!(check().await, Err(CoreError::PolicyDenied(_))));
    run_git(&root, &["worktree", "unlock", &saved.path]);
    run_git(path, &["checkout", "-q", "--detach"]);
    assert!(matches!(check().await, Err(CoreError::PolicyDenied(_))));
    run_git(path, &["checkout", "-q", "-b", "replacement"]);
    assert!(matches!(check().await, Err(CoreError::PolicyDenied(_))));
}

#[tokio::test]
async fn scheduled_checkout_rejects_an_unrelated_repository_at_the_registered_path() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, _) = project(&core, &dir, "app").await;
    let thread = thread_in(&core, &project, Some("feature")).await;
    let saved = thread.worktree.unwrap();
    let path = Path::new(&saved.path);
    std::fs::rename(path, path.with_file_name("original")).unwrap();
    repo(path);
    run_git(path, &["checkout", "-q", "-b", &saved.branch]);
    assert!(
        core.verify_linked_checkout(&project.id, path, &saved.branch)
            .await
            .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(path.join("a.txt")).unwrap(),
        "one\n"
    );
}

#[tokio::test]
async fn scheduled_checkout_fires_on_distinct_branches_and_refuses_another_threads_run() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, _) = project(&core, &dir, "app").await;
    let first = thread_in(&core, &project, Some("first")).await;
    let second = thread_in(&core, &project, Some("second")).await;
    let shared = thread_in(&core, &project, Some("first")).await;
    assert_eq!(first.cwd, shared.cwd);
    assert_ne!(
        first.worktree.as_ref().unwrap().branch,
        second.worktree.as_ref().unwrap().branch
    );

    let schedule = |thread: &str, prompt: &str| {
        let request = serde_json::from_value(serde_json::json!({
            "project_id": project.id, "thread_id": thread, "name": prompt,
            "engine": "claude", "prompt": prompt,
            "schedule": { "kind": "interval", "every_minutes": 5 }
        }))
        .unwrap();
        core.save_task(request, "test").unwrap()
    };
    let a = schedule(&first.id, "first prompt");
    let b = schedule(&second.id, "second prompt");
    let blocked = schedule(&shared.id, "must not run");

    // Fire from persisted thread bindings after the service restarts.
    let config = core.config.clone();
    drop(core);
    let core = Core::open(config).unwrap();

    // Hold the queues behind their own active runs so no provider is invoked.
    for thread in [&first, &second] {
        core.store
            .admit_run(Admission {
                thread_id: &thread.id,
                prompt: "busy",
                actor: "test",
            })
            .unwrap();
    }
    let (left, right) = tokio::join!(core.run_task(&a.id), core.run_task(&b.id));
    assert_eq!(left.unwrap(), first.id);
    assert_eq!(right.unwrap(), second.id);
    for (task, thread) in [(&a, &first), (&b, &second)] {
        let queue = core.store.list_queue(&thread.id).unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].prompt, task.prompt);
        assert_eq!(
            core.task_runs(&task.id).unwrap()[0].thread_id.as_ref(),
            Some(&thread.id)
        );
    }

    assert!(core.run_task(&blocked.id).await.is_err());
    assert!(core.store.list_queue(&shared.id).unwrap().is_empty());
    let history = core.task_runs(&blocked.id).unwrap();
    assert_eq!(history[0].outcome, "refused");
    assert!(
        history[0]
            .error
            .as_deref()
            .unwrap()
            .contains("Another thread")
    );
}

#[tokio::test]
async fn scheduled_checkout_has_one_owner_across_enqueue_drain_and_hold() {
    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, _) = project(&core, &dir, "app").await;
    let a = thread_in(&core, &project, Some("shared")).await;
    let b = thread_in(&core, &project, Some("shared")).await;
    assert_ne!(a.id, b.id);
    assert_eq!(a.cwd, b.cwd);

    // Both firings have already read their idle destinations. Pause before drain
    // to exercise the queue transaction without starting an engine.
    let store = &core.store;
    let gate = std::sync::Barrier::new(2);
    let enqueue = |thread: &orbyn_contracts::Thread| {
        gate.wait();
        store.enqueue_scheduled(thread, "scheduled")
    };
    let (left, right) = std::thread::scope(|scope| {
        let left = scope.spawn(|| enqueue(&a));
        let right = enqueue(&b);
        (left.join().unwrap(), right)
    });
    let (owner, other) = match (left, right) {
        (Ok(_), Err(_)) => (&a, &b),
        (Err(_), Ok(_)) => (&b, &a),
        _ => panic!("exactly one scheduled thread must claim the checkout"),
    };
    assert!(store.list_queue(&other.id).unwrap().is_empty());
    let (run, _) = store.admit_next(&owner.id, "test").unwrap().unwrap();
    assert!(store.enqueue_scheduled(other, "during run").is_err());
    let follow_up = store.enqueue_scheduled(owner, "same thread").unwrap();
    store
        .finish_run(
            &run.id,
            orbyn_contracts::RunState::Failed,
            Some("test failure"),
        )
        .unwrap();
    assert!(store.queued(&follow_up.id).unwrap().held);
    assert!(store.enqueue_scheduled(other, "during hold").is_err());
    assert!(store.list_queue(&other.id).unwrap().is_empty());

    store.remove_queued(&follow_up.id).unwrap();
    store.enqueue_scheduled(other, "available again").unwrap();
}

#[tokio::test]
async fn worktrees_expose_blocking_thread_metadata_and_avoid_false_cross_project_locks() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let parent_dir = dir.path().join("workspace");
    write(&parent_dir.join("root.txt"), "root\n");
    let nested_dir = repo(&parent_dir.join("nested/child"));
    let parent = core
        .add_project(&parent_dir.to_string_lossy())
        .await
        .unwrap();
    let parent = core.store.trust_project(&parent.id, "test").unwrap();
    let child = core
        .add_project(&nested_dir.to_string_lossy())
        .await
        .unwrap();
    let child = core.store.trust_project(&child.id, "test").unwrap();

    let child_thread = thread_in(&core, &child, None).await;
    core.store
        .admit_run(Admission {
            thread_id: &child_thread.id,
            prompt: "working in child",
            actor: "test",
        })
        .unwrap();

    let child_list = core
        .explorer_worktrees(&child.id, None, true)
        .await
        .unwrap();
    assert_eq!(
        child_list.worktrees[0].blocking_thread_id.as_deref(),
        Some(child_thread.id.as_str())
    );
    assert_eq!(
        child_list.worktrees[0].blocking_thread_title.as_deref(),
        Some(child_thread.title.as_str())
    );

    // An active run in the nested child project must not falsely lock the unrelated parent project.
    let parent_list = core
        .explorer_worktrees(&parent.id, None, true)
        .await
        .unwrap();
    let parent_row = &parent_list.worktrees[0];
    assert!(parent_row.blocking_thread_id.is_none());
    assert!(parent_row.blocking_thread_title.is_none());
    assert!(!parent_row.read_only);
    core.code_checkout(
        &parent.id,
        &parent_row.id,
        None,
        parent_row.checkout_revision.as_deref().unwrap(),
    )
    .await
    .unwrap()
    .file_action(
        orbyn_contracts::ExplorerFileAction::CreateFile {
            path: "parent-write.txt".into(),
        },
        "test",
    )
    .await
    .unwrap();
    assert!(parent_dir.join("parent-write.txt").is_file());
}

#[cfg(unix)]
#[tokio::test]
async fn live_engine_console_marks_worktree_blocked_with_blocker_thread_metadata() {
    use crate::agents::console::CONSOLE_TERMINAL;
    use crate::host::terminal::{PtySpec, TerminalLabel};

    let dir = TempDir::new();
    let core = core(&dir).await;
    let (project, root) = project(&core, &dir, "app").await;
    let main_thread = thread_in(&core, &project, None).await;
    let other_thread = thread_in(&core, &project, Some("other")).await;

    core.terminals
        .open_named(
            &main_thread.id,
            CONSOLE_TERMINAL,
            TerminalLabel::default(),
            PtySpec {
                program: "/bin/sleep".into(),
                args: vec!["30".into()],
                cwd: root,
                cols: 80,
                rows: 24,
                engine: false,
            },
        )
        .unwrap();

    let listed = core
        .explorer_worktrees(&project.id, Some(&other_thread.id), true)
        .await
        .unwrap();
    let main = &listed.worktrees[0];
    assert!(main.read_only);
    assert_eq!(
        main.read_only_reason,
        Some(ExplorerReadOnlyReason::OtherSession)
    );
    assert!(main.threads[0].running);
    assert_eq!(
        main.blocking_thread_id.as_deref(),
        Some(main_thread.id.as_str())
    );
    assert_eq!(
        main.blocking_thread_title.as_deref(),
        Some(main_thread.title.as_str())
    );

    core.terminals
        .named(&main_thread.id, CONSOLE_TERMINAL)
        .unwrap()
        .kill();
}
