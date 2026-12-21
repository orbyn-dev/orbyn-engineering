use super::ops::parse_grep;
use super::scope_guard::{inside, open_inside};
use crate::governance::approvals::WriteScope;

#[cfg(unix)]
#[test]
fn read_open_rejects_a_fifo_without_waiting_for_a_writer() {
    let dir = crate::testing::TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    let fifo = root.join("image.png");
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: name owns a NUL-terminated path for the duration of mkfifo.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let scope = WriteScope {
        checkout: root.clone(),
        engine_cwd: root,
        excluded: Vec::new(),
        data_dir: None,
    };
    assert!(open_inside(&scope, "image.png", &fifo).is_err());
}

#[test]
fn grep_fields_keep_colons_in_paths_and_text() {
    let hits = parse_grep(b"a:b.rs\x007\x00let x: u8\nc.rs\x001\x00y\n");
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].path, "a:b.rs");
    assert_eq!(hits[0].line, 7);
    assert_eq!(hits[0].text, "let x: u8");
}

#[test]
fn git_metadata_is_out_of_reach() {
    let dir = crate::testing::TempDir::new();
    let scope = WriteScope {
        checkout: dir.path().to_path_buf(),
        engine_cwd: dir.path().to_path_buf(),
        excluded: Vec::new(),
        data_dir: None,
    };
    for bad in [
        ".git/config",
        ".GIT/config",
        "src/.Git/hooks/x",
        "/etc/hosts",
        "../x",
    ] {
        assert!(inside(&scope, bad).is_err(), "{bad}");
    }
    assert!(inside(&scope, "src/a.rs").is_ok());
}

#[test]
fn protected_account_files_are_refused_by_checkout_reads() {
    let dir = crate::testing::TempDir::new();
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join("workspace/repo/p")).unwrap();
    let protected = data.join("account-keys-default.store");
    std::fs::write(&protected, "secret").unwrap();
    let scope = WriteScope {
        checkout: crate::util::canonicalize(dir.path()).unwrap(),
        engine_cwd: crate::util::canonicalize(dir.path()).unwrap(),
        excluded: Vec::new(),
        data_dir: Some(data.clone()),
    };
    let relative = "data/account-keys-default.store";
    assert!(inside(&scope, relative).is_err());
    assert!(open_inside(&scope, relative, &protected).is_err());
    assert!(inside(&scope, "data/workspace/repo/p/file.txt").is_ok());
}

#[cfg(unix)]
#[test]
fn a_link_into_git_metadata_is_refused() {
    let dir = crate::testing::TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/config"), "secret").unwrap();
    std::os::unix::fs::symlink(".git", root.join("meta")).unwrap();
    std::os::unix::fs::symlink(".git/config", root.join("cfg")).unwrap();
    let scope = WriteScope {
        checkout: root.clone(),
        engine_cwd: root,
        excluded: Vec::new(),
        data_dir: None,
    };
    assert!(inside(&scope, "meta/config").is_err());
    assert!(inside(&scope, "cfg").is_err());
}

#[cfg(unix)]
#[test]
fn a_final_link_is_judged_where_it_lands_and_never_followed() {
    use super::scope_guard::link_lands_inside;

    let dir = crate::testing::TempDir::new();
    let root = crate::util::canonicalize(dir.path()).unwrap();
    let checkout = root.join("checkout");
    for folder in ["repo", ".git"] {
        std::fs::create_dir_all(checkout.join(folder)).unwrap();
    }
    std::fs::write(checkout.join(".git/config"), "secret").unwrap();
    std::fs::write(checkout.join("a.txt"), "in").unwrap();
    std::fs::write(checkout.join("repo/x.txt"), "x").unwrap();
    std::fs::write(root.join("outside.txt"), "out").unwrap();
    let scope = WriteScope {
        checkout: checkout.clone(),
        engine_cwd: checkout.clone(),
        excluded: vec![checkout.join("repo")],
        data_dir: None,
    };
    use std::os::unix::fs::symlink;
    // A link out of the checkout, absolute or relative to its own folder.
    symlink(root.join("outside.txt"), checkout.join("outside-link")).unwrap();
    symlink("../outside.txt", checkout.join("relative-outside")).unwrap();
    // A link that lands inside, through Git's folder, in the excluded folder, or nowhere.
    symlink("a.txt", checkout.join("inside-link")).unwrap();
    symlink(".git/config", checkout.join("git-link")).unwrap();
    symlink("repo/x.txt", checkout.join("repo-link")).unwrap();
    symlink("missing.txt", checkout.join("broken-link")).unwrap();
    for (link, lands) in [
        ("inside-link", true),
        ("outside-link", false),
        ("relative-outside", false),
        ("git-link", false),
        ("repo-link", false),
        ("broken-link", false),
    ] {
        assert_eq!(
            link_lands_inside(&scope, &checkout.join(link)),
            lands,
            "{link}"
        );
    }
}

async fn setup_project_thread(
    dir: &crate::testing::TempDir,
) -> (crate::app::Core, String, String, std::path::PathBuf) {
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = crate::app::Core::open(config).unwrap();
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project_dir = dir.path().join("proj");
    std::fs::create_dir_all(&project_dir).unwrap();
    std::fs::write(project_dir.join("keep.txt"), "original\n").unwrap();
    let project_dir = crate::util::canonicalize(&project_dir).unwrap();
    let project = core
        .add_project(&project_dir.to_string_lossy())
        .await
        .unwrap();
    core.store.trust_project(&project.id, "user").unwrap();
    let thread = core
        .store
        .create_thread(crate::store::NewThread {
            project_id: project.id.clone(),
            title: "t".into(),
            engine: "claude".into(),
            model: None,
            cwd: project_dir.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    (core, project.id, thread.id, project_dir)
}

fn file_write_audit_count(core: &crate::app::Core) -> i64 {
    core.store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM audit_events WHERE action = 'file.write'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn save_temp_debris(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".orbyn-save-"))
        .collect()
}

#[tokio::test]
async fn failed_write_file_leaves_no_temp_debris_or_phantom_audit_event() {
    let dir = crate::testing::TempDir::new();
    let (core, _project_id, thread_id, project_dir) = setup_project_thread(&dir).await;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        struct RestoreWritable(std::path::PathBuf);
        impl Drop for RestoreWritable {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
            }
        }

        let locked = project_dir.join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::write(locked.join("target.txt"), "original\n").unwrap();
        let before_locked = core
            .read_file(&thread_id, "locked/target.txt")
            .await
            .unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        let _restore = RestoreWritable(locked.clone());

        // `std::fs::read(&full)` and `base_revision` check succeed; failure occurs
        // inside `atomic_write` when creating the temp file in the read-only folder.
        let err = core
            .write_file(
                &thread_id,
                &orbyn_contracts::WriteFile {
                    path: "locked/target.txt".into(),
                    content: "must not be written\n".into(),
                    base_revision: Some(before_locked.revision),
                    repo_id: None,
                },
                "user",
            )
            .await;
        assert!(err.is_err());
        assert!(save_temp_debris(&locked).is_empty());
        assert_eq!(
            std::fs::read_to_string(locked.join("target.txt")).unwrap(),
            "original\n"
        );
        assert_eq!(
            file_write_audit_count(&core),
            0,
            "failed atomic_write must not append a phantom file.write audit event"
        );
    }

    // A valid write succeeds and records exactly one audit event.
    let before = core.read_file(&thread_id, "keep.txt").await.unwrap();
    core.write_file(
        &thread_id,
        &orbyn_contracts::WriteFile {
            path: "keep.txt".into(),
            content: "updated\n".into(),
            base_revision: Some(before.revision),
            repo_id: None,
        },
        "user",
    )
    .await
    .unwrap();
    assert!(save_temp_debris(&project_dir).is_empty());
    assert_eq!(file_write_audit_count(&core), 1);
}

#[tokio::test]
async fn externally_deleted_project_directory_is_handled_gracefully() {
    let dir = crate::testing::TempDir::new();
    let (core, project_id, thread_id, project_dir) = setup_project_thread(&dir).await;

    std::fs::remove_dir_all(&project_dir).unwrap();
    assert!(!project_dir.exists());

    assert!(core.read_file(&thread_id, "keep.txt").await.is_err());
    assert!(
        core.write_file(
            &thread_id,
            &orbyn_contracts::WriteFile {
                path: "keep.txt".into(),
                content: "new\n".into(),
                base_revision: None,
                repo_id: None,
            },
            "user",
        )
        .await
        .is_err()
    );
    assert!(
        !project_dir.exists(),
        "failed write must not recreate a deleted project directory"
    );
    assert_eq!(file_write_audit_count(&core), 0);

    core.remove_project(&project_id, false, false)
        .await
        .expect("remove_project handles a missing non-worktree directory");
}

#[test]
fn keybindings_write_rules_failure_cleans_up_partial_temp_file() {
    let dir = crate::testing::TempDir::new();
    let target_dir = dir.path().join("keybindings.json");
    std::fs::create_dir(&target_dir).unwrap();
    let rule = orbyn_contracts::KeybindingRule {
        key: "mod+k".into(),
        command: "sidebar.toggle".into(),
        when: None,
        remove: false,
    };
    let err = crate::settings::keybindings::write_rules(&target_dir, &[rule]);
    assert!(err.is_err());
    let debris: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".orbyn-keybindings-")
        })
        .collect();
    assert!(debris.is_empty(), "left temp files behind: {debris:?}");
}
