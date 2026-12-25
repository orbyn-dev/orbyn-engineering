use super::*;
#[cfg(unix)]
use crate::source_control::git::{git, text};
use crate::util::canonicalize;
use serde_json::json;

#[tokio::test]
async fn first_launch_offline_is_a_working_library_at_once() {
    let dir = TempDir::new();
    let url = offline_url(&dir);
    let workspace = workspace(&dir, &url, Some(bundle(&dir)));
    workspace.provision().await.unwrap();
    let root = workspace.root().unwrap();
    assert!(root.ends_with("workspace"));
    assert!(root.join("LICENSE").is_file(), "the notice ships with it");
    // The link works, or is the text file Git would leave on Windows.
    let link = root.join(".claude/skills/one");
    assert!(link.join("SKILL.md").is_file() || link.is_file());
    validate_library(&root).await.unwrap();
    let status = workspace.compute_status(&[]).await.unwrap();
    assert!(status.configured);
    let library = status.library.unwrap();
    assert!(library.snapshot);
    assert!(!library.dirty, "{:?}", library.dirty_files);
    assert_eq!(library.revision, "abc123");
    assert_eq!(workspace.identity().await.unwrap().0, "abc123");
    assert!(Workspace::leftovers(root.parent().unwrap()).is_empty());
}

#[tokio::test]
async fn with_no_bundle_there_is_still_a_library() {
    let dir = TempDir::new();
    let url = offline_url(&dir);
    let workspace = workspace(&dir, &url, None);
    workspace.provision().await.unwrap();
    validate_library(&workspace.root().unwrap()).await.unwrap();
    assert_eq!(workspace.identity().await.unwrap().0, UNBUNDLED);
}

#[tokio::test]
async fn a_second_launch_changes_nothing() {
    let dir = TempDir::new();
    let url = offline_url(&dir);
    let first = workspace(&dir, &url, Some(bundle(&dir)));
    first.provision().await.unwrap();
    let root = first.root().unwrap();
    std::fs::write(root.join("repo/kept"), "x").unwrap();
    drop(first);
    let second = workspace(&dir, &url, Some(bundle(&dir)));
    second.provision().await.unwrap();
    assert!(root.join("repo/kept").is_file());
}

#[tokio::test]
async fn an_interrupted_unpack_is_cleared_and_redone() {
    let dir = TempDir::new();
    let url = offline_url(&dir);
    let workspace = workspace(&dir, &url, Some(bundle(&dir)));
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join(".workspace-torn/skills")).unwrap();
    workspace.provision().await.unwrap();
    assert!(Workspace::leftovers(&data).is_empty());
    validate_library(&workspace.root().unwrap()).await.unwrap();
}

#[tokio::test]
async fn a_crash_after_saving_but_before_the_folder_arrived_provisions_again() {
    let dir = TempDir::new();
    let url = offline_url(&dir);
    let first = workspace(&dir, &url, Some(bundle(&dir)));
    first.provision().await.unwrap();
    let root = first.root().unwrap();
    drop(first);
    std::fs::remove_dir_all(&root).unwrap();
    let second = workspace(&dir, &url, Some(bundle(&dir)));
    second.provision().await.unwrap();
    validate_library(&root).await.unwrap();
}

#[tokio::test]
async fn a_torn_replacement_goes_back_or_finishes_and_keeps_projects() {
    let dir = TempDir::new();
    let url = offline_url(&dir);
    let first = workspace(&dir, &url, Some(bundle(&dir)));
    first.provision().await.unwrap();
    let root = first.root().unwrap();
    std::fs::create_dir_all(root.join("repo/app")).unwrap();
    drop(first);
    let data = root.parent().unwrap().to_path_buf();
    // Stopped before the new library moved in.
    let old = data.join(".workspace-old-a");
    std::fs::rename(&root, &old).unwrap();
    let second = workspace(&dir, &url, Some(bundle(&dir)));
    second.provision().await.unwrap();
    assert!(root.join("repo/app").is_dir());
    assert!(!old.exists());
    // Stopped with the new library in place and `repo/` still in the old one.
    let old = data.join(".workspace-old-b");
    std::fs::rename(&root, &old).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("new"), "x").unwrap();
    let third = workspace(&dir, &url, Some(bundle(&dir)));
    third.provision().await.unwrap();
    assert!(root.join("repo/app").is_dir());
    assert!(root.join("new").is_file());
    assert!(!old.exists());
}

#[tokio::test]
async fn a_failed_clone_leaves_the_snapshot_and_leaves_nothing_else() {
    let dir = TempDir::new();
    let url = offline_url(&dir);
    let workspace = workspace(&dir, &url, Some(bundle(&dir)));
    workspace.provision().await.unwrap();
    let root = workspace.root().unwrap();
    assert!(workspace.upgrade_snapshot(true).await.is_err());
    validate_library(&root).await.unwrap();
    assert!(
        workspace
            .compute_status(&[])
            .await
            .unwrap()
            .library
            .unwrap()
            .snapshot
    );
    assert!(Workspace::leftovers(root.parent().unwrap()).is_empty());
}

#[tokio::test]
async fn replacement_waits_for_a_library_reader_and_its_git_child() {
    use std::future::{Future, poll_fn};
    use std::process::Stdio;
    use std::task::Poll;

    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let workspace = workspace(&dir, &upstream.to_string_lossy(), None);
    workspace.provision().await.unwrap();
    let root = workspace.root().unwrap();

    // Use the same guard as public readers, with a real Git process whose cwd
    // stays in the old library until its pipe closes. No global Git overrides.
    let reader = workspace.library_access.read().await;
    let mut child = tokio::process::Command::new("git")
        .args(["cat-file", "--batch-check"])
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"HEAD\n")
        .await
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(5), output.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    assert!(line.contains(" commit "), "{line}");
    assert!(child.try_wait().unwrap().is_none());

    let mut upgrade = std::pin::pin!(workspace.upgrade_snapshot(false));
    tokio::select! {
        () = workspace.replacement_ready.notified() => {},
        result = &mut upgrade => panic!("replacement passed the live reader: {result:?}"),
        () = tokio::time::sleep(Duration::from_secs(10)) => panic!("clone never reached replacement"),
    }
    poll_fn(|cx| match upgrade.as_mut().poll(cx) {
        Poll::Pending => Poll::Ready(()),
        Poll::Ready(result) => panic!("replacement passed the live reader: {result:?}"),
    })
    .await;
    assert!(
        workspace.library_access.try_read().is_err(),
        "replacement must queue behind the live library reader"
    );
    assert_eq!(
        workspace.current().unwrap().snapshot.as_deref(),
        Some(UNBUNDLED)
    );

    drop(child.stdin.take());
    assert!(
        tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    drop(reader);
    assert!(
        tokio::time::timeout(Duration::from_secs(10), upgrade)
            .await
            .unwrap()
            .unwrap()
    );
    let library = workspace
        .compute_status(&[])
        .await
        .unwrap()
        .library
        .unwrap();
    assert!(!library.snapshot);
    assert_eq!(library.upstream.as_deref(), Some("origin/main"));
}

#[tokio::test]
async fn public_library_readers_wait_for_replacement() {
    use std::future::{Future, poll_fn};
    use std::task::Poll;

    async fn waits<F: Future>(workspace: &Workspace, reader: F) {
        let writer = workspace.library_access.write().await;
        let mut reader = std::pin::pin!(reader);
        poll_fn(|cx| match reader.as_mut().poll(cx) {
            Poll::Pending => Poll::Ready(()),
            Poll::Ready(_) => panic!("library reader passed the replacement guard"),
        })
        .await;
        // Queue a second writer after the reader. Once the first writer lets
        // go, the reader must get its reservation before this writer can.
        // A reader accidentally waiting on Git instead of the lock fails here.
        let mut next_writer = std::pin::pin!(workspace.library_access.write());
        poll_fn(|cx| match next_writer.as_mut().poll(cx) {
            Poll::Pending => Poll::Ready(()),
            Poll::Ready(_) => panic!("first writer did not retain its guard"),
        })
        .await;
        drop(writer);
        poll_fn(|cx| match next_writer.as_mut().poll(cx) {
            Poll::Pending => Poll::Ready(()),
            Poll::Ready(_) => panic!("library reader did not reserve the read guard"),
        })
        .await;
        let _ = tokio::time::timeout(Duration::from_secs(5), reader)
            .await
            .unwrap();
        drop(next_writer.await);
    }

    let dir = TempDir::new();
    let workspace = workspace(&dir, &offline_url(&dir), None);
    workspace.provision().await.unwrap();
    waits(&workspace, workspace.compute_status(&[])).await;
    waits(&workspace, workspace.identity()).await;
    waits(&workspace, workspace.upstream_revision()).await;
    waits(&workspace, workspace.fetch()).await;
    waits(&workspace, workspace.local_position()).await;
    waits(&workspace, workspace.update(true)).await;
    waits(&workspace, workspace.rollback()).await;
}

#[tokio::test]
async fn a_clone_replaces_the_snapshot_and_keeps_every_project() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let url = upstream.to_string_lossy().into_owned();
    let workspace = workspace(&dir, &url, Some(bundle(&dir)));
    workspace.provision().await.unwrap();
    let root = workspace.root().unwrap();
    std::fs::create_dir_all(root.join("repo/app")).unwrap();
    std::fs::write(root.join("repo/app/file"), "mine").unwrap();
    assert!(workspace.upgrade_snapshot(true).await.unwrap());
    assert_eq!(workspace.root().unwrap(), root);
    assert_eq!(std::fs::read(root.join("repo/app/file")).unwrap(), b"mine");
    let library = workspace
        .compute_status(&[])
        .await
        .unwrap()
        .library
        .unwrap();
    assert!(!library.snapshot);
    assert!(library.upstream.is_some(), "updates can arrive now");
    assert!(Workspace::leftovers(root.parent().unwrap()).is_empty());
    assert!(!workspace.upgrade_snapshot(true).await.unwrap());
}

#[tokio::test]
async fn local_edits_keep_the_snapshot() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let url = upstream.to_string_lossy().into_owned();
    let workspace = workspace(&dir, &url, Some(bundle(&dir)));
    workspace.provision().await.unwrap();
    let root = workspace.root().unwrap();
    std::fs::write(root.join("AGENTS.md"), "my own").unwrap();
    assert!(matches!(
        workspace.upgrade_snapshot(true).await,
        Err(CoreError::LibraryDirty(_))
    ));
    assert_eq!(std::fs::read(root.join("AGENTS.md")).unwrap(), b"my own");
}

#[tokio::test]
async fn an_ignored_file_beside_repo_keeps_the_snapshot() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let url = upstream.to_string_lossy().into_owned();
    let workspace = workspace(&dir, &url, Some(bundle(&dir)));
    workspace.provision().await.unwrap();
    let root = workspace.root().unwrap();
    std::fs::write(root.join(".gitignore"), "/repo/\n/notes\n").unwrap();
    run_git(&root, &["add", "."]);
    run_git(
        &root,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "-m",
            "x",
        ],
    );
    std::fs::write(root.join("notes"), "mine").unwrap();
    assert!(workspace.upgrade_snapshot(true).await.is_err());
    assert!(root.join("notes").is_file());
}

#[tokio::test]
async fn an_active_run_is_refused_only_to_a_caller_who_will_not_wait() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let url = upstream.to_string_lossy().into_owned();
    let workspace = workspace(&dir, &url, Some(bundle(&dir)));
    workspace.provision().await.unwrap();
    *workspace.moving_lock() = true;
    assert!(matches!(
        workspace.upgrade_snapshot(false).await,
        Err(CoreError::RunsActive)
    ));
    *workspace.moving_lock() = false;
    assert!(
        workspace
            .compute_status(&[])
            .await
            .unwrap()
            .library
            .unwrap()
            .snapshot
    );
}

#[tokio::test]
async fn an_adopted_library_survives_an_upgrade_untouched() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let url = offline_url(&dir);
    let first = workspace(&dir, &url, None);
    // The state an earlier version saved, with no `snapshot` key.
    let root = canonicalize(&upstream).unwrap();
    first
        .store
        .set_setting(
            STATE_KEY,
            &serde_json::to_string(&json!({
                "root": root, "adopted": true, "url": null, "rollback": null,
            }))
            .unwrap(),
        )
        .unwrap();
    drop(first);
    let second = workspace(&dir, &url, Some(bundle(&dir)));
    second.provision().await.unwrap();
    assert_eq!(second.root().unwrap(), root);
    assert!(!dir.path().join("data/workspace").exists());
    assert!(!second.upgrade_snapshot(true).await.unwrap());
    let library = second.compute_status(&[]).await.unwrap().library.unwrap();
    assert!(library.adopted && !library.snapshot);
}

#[tokio::test]
async fn an_old_clone_with_a_saved_state_stays_a_clone() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let url = upstream.to_string_lossy().into_owned();
    let first = workspace(&dir, &url, None);
    first
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: None,
        })
        .await
        .unwrap();
    let root = first.root().unwrap();
    drop(first);
    let second = workspace(&dir, &url, Some(bundle(&dir)));
    second.provision().await.unwrap();
    let library = second.compute_status(&[]).await.unwrap().library.unwrap();
    assert!(!library.snapshot);
    assert_eq!(second.root().unwrap(), root);
}

#[tokio::test]
async fn an_update_is_still_refused_while_the_clone_is_dirty() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let url = upstream.to_string_lossy().into_owned();
    let workspace = workspace(&dir, &url, Some(bundle(&dir)));
    workspace.provision().await.unwrap();
    workspace.upgrade_snapshot(true).await.unwrap();
    std::fs::write(upstream.join("new"), "x").unwrap();
    run_git(&upstream, &["add", "."]);
    run_git(&upstream, &["commit", "-q", "-m", "new"]);
    let root = workspace.root().unwrap();
    std::fs::write(root.join("AGENTS.md"), "edited").unwrap();
    assert!(matches!(
        workspace.update(true).await,
        Err(CoreError::LibraryDirty(_))
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn snapshot_and_upgraded_clone_persist_core_symlinks_true() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let url = upstream.to_string_lossy().into_owned();
    let workspace = workspace(&dir, &url, Some(bundle(&dir)));
    workspace.provision().await.unwrap();
    let root = workspace.root().unwrap();
    assert_eq!(
        text(
            &git(&root, &["config", "--local", "--get", "core.symlinks"])
                .await
                .unwrap()
        ),
        "true"
    );
    assert!(workspace.upgrade_snapshot(true).await.unwrap());
    assert_eq!(
        text(
            &git(&root, &["config", "--local", "--get", "core.symlinks"])
                .await
                .unwrap()
        ),
        "true"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn startup_provision_and_snapshot_upgrade_self_heal_missing_skill_links() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let url = upstream.to_string_lossy().into_owned();
    let first = workspace(&dir, &url, Some(bundle(&dir)));
    first.provision().await.unwrap();
    let root = first.root().unwrap();
    drop(first);

    // Simulate missing tracked skill symlinks before daemon startup.
    std::fs::remove_file(root.join(".claude/skills/one")).unwrap();
    assert!(!root.join(".claude/skills/one").exists());

    let second = workspace(&dir, &url, Some(bundle(&dir)));
    second.provision().await.unwrap();
    assert!(
        std::fs::symlink_metadata(root.join(".claude/skills/one"))
            .is_ok_and(|meta| meta.file_type().is_symlink()),
        "startup provision must self-heal missing tracked skill symlinks"
    );

    // Delete again and verify upgrade_snapshot self-heals instead of failing LibraryDirty.
    std::fs::remove_file(root.join(".claude/skills/one")).unwrap();
    assert!(second.upgrade_snapshot(true).await.unwrap());
    let library = second.compute_status(&[]).await.unwrap().library.unwrap();
    assert!(!library.snapshot);
    assert!(!library.dirty, "{:?}", library.dirty_files);
    assert!(library.native_skills);
}

#[tokio::test]
async fn corrupt_bundle_fails_install_snapshot_without_installing_workspace() {
    type Entry<'a> = (&'a str, Option<&'a str>, &'a str);
    let cat = r#"{"skills":[{"name":"one","category":"Engineering practice"}]}"#;
    let a: Entry<'_> = ("AGENTS.md", None, "# L\n");
    let c: Entry<'_> = ("skills/catalog.json", None, cat);
    let bad: &[Entry<'_>] = &[a, ("skills/catalog.json", None, "{")];
    let sym: &[Entry<'_>] = &[
        a,
        c,
        ("skills/one/SKILL.md", None, "---\nname: one\n---\n"),
        ("skills/one/leak.md", Some("../../AGENTS.md"), ""),
    ];
    for (label, entries) in [
        ("corrupt-tar", None),
        ("bad-catalog", Some(bad)),
        ("missing-skill", Some(&[a, c][..])),
        ("symlink-in-skills", Some(sym)),
    ] {
        let dir = TempDir::new();
        let bdir = dir.path().join("bundle");
        std::fs::create_dir_all(&bdir).unwrap();
        std::fs::write(bdir.join("REVISION"), "abc123\n").unwrap();
        if let Some(entries) = entries {
            tar_for_tests(&bdir.join("library.tar"), entries);
        } else {
            std::fs::write(bdir.join("library.tar"), b"not a tar").unwrap();
        }
        let ws = workspace(&dir, &offline_url(&dir), Some(bdir));
        let data = dir.path().join("data");
        assert!(
            ws.provision().await.is_err()
                && !data.join("workspace").exists()
                && ws.current().is_none()
                && Workspace::leftovers(&data).is_empty(),
            "{label}"
        );
    }
}

#[tokio::test]
async fn dirty_or_busy_upgrade_refusal_leaves_overlay_untouched() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let ws = workspace(&dir, &upstream.to_string_lossy(), Some(bundle(&dir)));
    ws.provision().await.unwrap();
    let root = ws.root().unwrap();
    let req = crate::tools::skills_refresh::SkillLibraryRefresh::directory(&upstream, "rev-old");
    ws.skill_library().refresh(req).await.unwrap();
    let rev = || ws.skill_library().current_revision();

    *ws.moving_lock() = true;
    let busy = ws.upgrade_snapshot(false).await;
    *ws.moving_lock() = false;
    assert!(matches!(busy, Err(CoreError::RunsActive)) && rev().as_deref() == Some("rev-old"));

    let reader = ws.library_access.read().await;
    let mut upgrade = std::pin::pin!(ws.upgrade_snapshot(false));
    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            () = ws.replacement_ready.notified() => {},
            res = &mut upgrade => panic!("upgrade passed live reader: {res:?}"),
        }
    })
    .await
    .expect("clone never reached replacement");
    std::fs::write(root.join("AGENTS.md"), "local edit").unwrap();
    drop(reader);

    assert!(matches!(upgrade.await, Err(CoreError::LibraryDirty(_))));
    let edited = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
    assert!(rev().as_deref() == Some("rev-old") && edited == "local edit");
}

#[tokio::test]
async fn disposable_caches_do_not_block_snapshot_upgrade() {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let ws = workspace(&dir, &upstream.to_string_lossy(), Some(bundle(&dir)));
    ws.provision().await.unwrap();
    let root = ws.root().unwrap();
    std::fs::write(
        root.join(".gitignore"),
        "/repo/\n.DS_Store\n__pycache__/\n*.pyc\n",
    )
    .unwrap();
    run_git(&root, &["add", ".gitignore"]);
    let commit = [
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "-qm",
        "x",
    ];
    run_git(&root, &commit);
    std::fs::write(root.join(".DS_Store"), "finder").unwrap();
    std::fs::create_dir_all(root.join("skills/one/__pycache__")).unwrap();
    std::fs::write(root.join("skills/one/__pycache__/m.cpython-312.pyc"), "pyc").unwrap();
    std::fs::write(root.join("skills/one/helper.pyc"), "pyc").unwrap();
    assert!(ws.upgrade_snapshot(true).await.unwrap());
}
