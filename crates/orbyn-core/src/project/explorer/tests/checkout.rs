//! Code roots must work when there has never been a thread.
use super::*;
use orbyn_contracts::{
    ExplorerFileAction, OpenCheckoutFileOutside, OpenTerminal, SetCheckoutStage, WriteFile,
};

async fn open(core: &Arc<Core>, project: &Project) -> CodeCheckout {
    let listed = core
        .explorer_worktrees(&project.id, None, true)
        .await
        .unwrap();
    let row = &listed.worktrees[0];
    core.code_checkout(
        &project.id,
        &row.id,
        None,
        row.checkout_revision.as_deref().unwrap(),
    )
    .await
    .unwrap()
}

fn edit(path: &str, base: Option<String>) -> WriteFile {
    WriteFile {
        path: path.into(),
        base_revision: base,
        content: "my changes\n".into(),
        repo_id: None,
    }
}

#[tokio::test]
async fn non_git_search_save_and_replacement_are_bound_to_the_open_directory() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let path = dir.path().join("notes");
    write(&path.join("notes.md"), "original\n");
    let project = core.add_project(&path.to_string_lossy()).await.unwrap();
    let project = core.store.trust_project(&project.id, "test").unwrap();
    let doc = open(&core, &project)
        .await
        .read("notes.md".into(), false)
        .await
        .unwrap();
    let saved = open(&core, &project)
        .await
        .save(edit("notes.md", Some(doc.revision.clone())), "test")
        .await
        .unwrap();
    assert_ne!(saved.revision, doc.revision);
    let hits = open(&core, &project)
        .await
        .search("changes".into(), true)
        .await
        .unwrap();
    assert!(!hits.truncated);
    let hits = hits.hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, "notes.md");
    assert_eq!(hits[0].line, 1);
    assert!(open(&core, &project).await.diff(false).await.is_err());
    let stale = open(&core, &project).await;
    std::fs::rename(&path, dir.path().join("old")).unwrap();
    write(&path.join("notes.md"), "my changes\n");
    assert!(
        stale
            .save(edit("notes.md", Some(saved.revision)), "test")
            .await
            .is_err()
    );
    assert!(core.store.list_threads(None, false).unwrap().is_empty());
}

#[tokio::test]
async fn code_refuses_escapes_and_rechecks_ownership_when_an_edit_is_saved() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    for path in ["../outside", ".git/config", "/etc/hosts"] {
        assert!(
            open(&core, &project)
                .await
                .read(path.into(), false)
                .await
                .is_err()
        );
        assert!(
            open(&core, &project)
                .await
                .save(edit(path, None), "test")
                .await
                .is_err()
        );
    }
    let document = open(&core, &project)
        .await
        .read("a.txt".into(), false)
        .await
        .unwrap();
    let pending = open(&core, &project).await;
    let thread = thread_in(&core, &project, None).await;
    core.store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "go",
            actor: "test",
        })
        .unwrap();
    assert!(matches!(
        pending
            .save(edit("a.txt", Some(document.revision)), "test")
            .await,
        Err(CoreError::PolicyDenied(_))
    ));
    let checkout = open(&core, &project).await;
    assert!(checkout.allow_terminal_input().is_err());
    assert!(
        checkout
            .stage(
                SetCheckoutStage {
                    path: "a.txt".into(),
                    staged: true
                },
                "test"
            )
            .await
            .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "one\n"
    );
}

#[tokio::test]
async fn staging_is_literal_and_a_directory_action_never_stages_its_children() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    write(&root.join("a[1].txt"), "literal\n");
    write(&root.join("a1.txt"), "other\n");
    std::fs::remove_dir_all(root.join("src")).unwrap();
    assert!(
        open(&core, &project)
            .await
            .stage(
                SetCheckoutStage {
                    path: "src".into(),
                    staged: true
                },
                "test"
            )
            .await
            .is_err()
    );
    open(&core, &project)
        .await
        .stage(
            SetCheckoutStage {
                path: "a[1].txt".into(),
                staged: true,
            },
            "test",
        )
        .await
        .unwrap();
    let staged = open(&core, &project).await.diff(true).await.unwrap();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].path, "a[1].txt");
}

#[tokio::test]
async fn a_shell_can_reconnect_only_to_its_own_checkout_without_a_thread() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (first, root) = project(&core, &dir, "app").await;
    let (second, _) = project(&core, &dir, "second").await;
    let info = open(&core, &first)
        .await
        .open_terminal(
            OpenTerminal {
                title: Some("Build".into()),
                split_of: None,
                direction: None,
                cols: None,
                rows: None,
            },
            "test",
        )
        .await
        .unwrap();
    let reconnect = open(&core, &first).await;
    assert_eq!(reconnect.list_terminals().len(), 1);
    assert_eq!(Path::new(info.cwd.as_deref().unwrap()), root);
    assert!(reconnect.terminal(&info.id).is_ok());
    assert!(core.terminals.named(&info.thread_id, &info.id).is_none());
    let other = open(&core, &second).await;
    assert!(other.terminal(&info.id).is_err());
    assert!(other.close_terminal(&info.id).is_err());
    reconnect.rename_terminal(&info.id, "Tests").unwrap();
    reconnect.close_terminal(&info.id).unwrap();
    assert!(reconnect.list_terminals().is_empty());
    assert!(core.store.list_threads(None, false).unwrap().is_empty());
}

#[tokio::test]
async fn case_only_file_and_folder_renames_succeed_cleanly() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, root) = project(&core, &dir, "app").await;
    write(&root.join("Foo.ts"), "export const x = 1;\n");
    write(&root.join("MyDir/nested.txt"), "inside\n");

    open(&core, &project)
        .await
        .file_action(
            ExplorerFileAction::Move {
                path: "Foo.ts".into(),
                destination: "foo.ts".into(),
            },
            "test",
        )
        .await
        .unwrap();
    let file_names: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(file_names.iter().any(|name| name == "foo.ts"));
    assert!(!file_names.iter().any(|name| name == "Foo.ts"));
    assert!(
        !file_names
            .iter()
            .any(|name| name.starts_with(".orbyn-rename-"))
    );
    assert_eq!(
        std::fs::read_to_string(root.join("foo.ts")).unwrap(),
        "export const x = 1;\n"
    );

    open(&core, &project)
        .await
        .file_action(
            ExplorerFileAction::Move {
                path: "MyDir".into(),
                destination: "mydir".into(),
            },
            "test",
        )
        .await
        .unwrap();
    let dir_names: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(dir_names.iter().any(|name| name == "mydir"));
    assert!(!dir_names.iter().any(|name| name == "MyDir"));
    assert_eq!(
        std::fs::read_to_string(root.join("mydir/nested.txt")).unwrap(),
        "inside\n"
    );
}

#[tokio::test]
async fn open_outside_validates_paths_positions_and_editors_without_a_thread() {
    let dir = TempDir::new();
    let core = Arc::new(core(&dir).await);
    let (project, _root) = project(&core, &dir, "app").await;

    for req in [
        OpenCheckoutFileOutside {
            path: "../outside.txt".into(),
            editor: Some("vscode".into()),
            reveal: None,
            line: None,
            column: None,
        },
        OpenCheckoutFileOutside {
            path: ".git/config".into(),
            editor: None,
            reveal: Some(true),
            line: None,
            column: None,
        },
        OpenCheckoutFileOutside {
            path: "a.txt".into(),
            editor: Some("unknown-editor".into()),
            reveal: None,
            line: None,
            column: None,
        },
        OpenCheckoutFileOutside {
            path: "a.txt".into(),
            editor: None,
            reveal: None,
            line: None,
            column: None,
        },
        OpenCheckoutFileOutside {
            path: "a.txt".into(),
            editor: Some("vscode".into()),
            reveal: None,
            line: Some(0),
            column: None,
        },
        OpenCheckoutFileOutside {
            path: "a.txt".into(),
            editor: Some("vscode".into()),
            reveal: None,
            line: None,
            column: Some(3),
        },
    ] {
        assert!(matches!(
            open(&core, &project).await.open_outside(req, "test").await,
            Err(CoreError::Invalid(_))
        ));
    }

    assert!(matches!(
        open(&core, &project)
            .await
            .open_outside(
                OpenCheckoutFileOutside {
                    path: "does-not-exist.txt".into(),
                    editor: None,
                    reveal: Some(true),
                    line: None,
                    column: None,
                },
                "test"
            )
            .await,
        Err(CoreError::FileMissing)
    ));
    assert!(core.store.list_threads(None, false).unwrap().is_empty());
}
