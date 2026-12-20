#[test]
fn a_git_process_never_inherits_the_service_repository_location() {
    let command = super::command(std::path::Path::new("."));
    let envs: std::collections::BTreeMap<_, _> = command
        .as_std()
        .get_envs()
        .map(|(name, value)| (name.to_string_lossy().into_owned(), value.is_none()))
        .collect();
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ] {
        assert_eq!(
            envs.get(name),
            Some(&true),
            "{name} is removed from the child"
        );
    }
}

#[test]
fn a_git_process_never_prompts_for_credentials() {
    let command = super::command(std::path::Path::new("."));
    let prompt = command
        .as_std()
        .get_envs()
        .find(|(name, _)| name.to_string_lossy() == "GIT_TERMINAL_PROMPT")
        .and_then(|(_, value)| value)
        .map(|value| value.to_string_lossy().into_owned());
    assert_eq!(prompt.as_deref(), Some("0"));
}

#[test]
fn only_network_git_operations_get_the_bounded_timeout() {
    for args in [
        &["fetch", "--quiet", "--no-recurse-submodules"][..],
        &[
            "-c",
            "core.symlinks=true",
            "clone",
            "--quiet",
            "--",
            "url",
            "target",
        ][..],
        &["ls-remote", "origin"][..],
    ] {
        assert!(super::exec::is_network_op(args), "{args:?}");
    }
    for args in [
        &["merge", "--ff-only", "--quiet", "abc123"][..],
        &[
            "-c",
            "core.symlinks=true",
            "checkout",
            "--quiet",
            "--detach",
            "abc123",
        ][..],
        &["status", "--porcelain", "--ignored"][..],
    ] {
        assert!(!super::exec::is_network_op(args), "{args:?}");
    }
    assert!(super::exec::NETWORK_GIT_TIMEOUT <= std::time::Duration::from_secs(300));
}

use super::*;
use orbyn_util::testing::TempDir;

#[tokio::test]
async fn only_the_byte_exact_helper_carries_the_crew_flags() {
    let dir = TempDir::new();
    orbyn_util::testing::run_git(dir.path(), &["init", "-q"]);
    for (key, value) in [
        ("core.autocrlf", "true"),
        ("core.safecrlf", "true"),
        ("core.untrackedCache", "true"),
    ] {
        orbyn_util::testing::run_git(dir.path(), &["config", key, value]);
        let hardened = git_hardened(dir.path(), &["config", "--get", key])
            .await
            .unwrap();
        assert_eq!(text(&hardened), "true", "{key} must stay as configured");
        let exact = git_byte_exact(dir.path(), &["config", "--get", key])
            .await
            .unwrap();
        assert_eq!(text(&exact), "false", "{key} is off for byte-exact checks");
    }
}

/// Line-ending conversion stays on for a hardened read on purpose. The working-tree reads it serves
/// (`status`, `diff`) compare a checkout against its index, so forcing the conversion off reports a clean
/// `core.autocrlf=true` checkout as changed; only the byte-exact read that decides turns it off, and there
/// the same bytes must read as a change. The index is rebuilt without stat info so Git compares content
/// instead of trusting its cache. Measured on Git for Windows 2.43.
#[tokio::test]
async fn hardened_reads_keep_the_checkouts_line_ending_conversion() {
    let dir = TempDir::new();
    let root = dir.path();
    for args in [
        &["init", "-q"][..],
        &["config", "core.autocrlf", "true"][..],
        // An inherited `core.safecrlf=true` refuses the LF-only fixture written below, so pin
        // it: this repository's settings decide the test, not the machine's.
        &["config", "core.safecrlf", "false"][..],
        &["config", "user.email", "review@example.invalid"][..],
        &["config", "user.name", "Review"][..],
    ] {
        orbyn_util::testing::run_git(root, args);
    }
    std::fs::write(root.join("f.txt"), "a\nb\n").unwrap();
    orbyn_util::testing::run_git(root, &["add", "f.txt"]);
    orbyn_util::testing::run_git(root, &["commit", "-qm", "one"]);
    // The checkout now holds CRLF bytes where the index holds LF, as `core.autocrlf=true` leaves it.
    std::fs::write(root.join("f.txt"), "a\r\nb\r\n").unwrap();
    std::fs::remove_file(root.join(".git/index")).unwrap();
    orbyn_util::testing::run_git(root, &["read-tree", "HEAD"]);
    assert_eq!(
        text(
            &git_hardened(root, &["status", "--porcelain"])
                .await
                .unwrap()
        ),
        "",
        "a hardened read must not report a clean line-ending checkout as changed"
    );
    assert_eq!(
        text(
            &git_byte_exact(root, &["status", "--porcelain"])
                .await
                .unwrap()
        ),
        "M f.txt",
        "the byte-exact read that decides must see the byte difference"
    );
}

#[test]
fn the_byte_exact_checks_need_attr_source_from_git_2_40() {
    for (output, supported) in [
        ("git version 2.39.5 (Apple Git-154)\n", false),
        ("git version 2.40.0\n", true),
        ("git version 2.45.1.windows.1\n", true),
        ("git version 3.0.0\n", true),
        ("not git", false),
    ] {
        assert_eq!(
            git_version(output).is_some_and(|version| version >= ATTR_SOURCE_FROM),
            supported,
            "{output}"
        );
    }
}

#[tokio::test]
async fn a_finished_git_leader_does_not_leave_helpers_holding_output() {
    let dir = TempDir::new();
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        git_raw(
            dir.path(),
            &[
                "-c",
                "alias.detach=!(sleep 1; echo escaped > escaped) &",
                "detach",
            ],
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(
        !dir.path().join("escaped").exists(),
        "Git waited for a detached helper to finish"
    );
}

#[tokio::test]
async fn cancelling_git_stops_its_helper_descendants() {
    let dir = TempDir::new();
    let root = dir.path().to_path_buf();
    let ready = root.join("ready");
    let escaped = root.join("escaped");
    let task = tokio::spawn(async move {
        // Git runs ! aliases through its shell on both supported platforms.
        // The descendant has a bounded lifetime even on the failing baseline.
        git_raw(
            &root,
            &[
                "-c",
                "alias.hold=!(sleep 1; echo escaped > escaped) & echo ready > ready; wait",
                "hold",
            ],
        )
        .await
    });
    orbyn_util::testing::poll_until(std::time::Duration::from_secs(5), || {
        assert!(
            !task.is_finished(),
            "Git fixture exited before its handshake"
        );
        ready.exists().then_some(())
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let escaped = orbyn_util::testing::poll_until(std::time::Duration::from_secs(2), || {
        escaped.exists().then_some(())
    })
    .await;
    assert!(escaped.is_none(), "Git's descendant survived cancellation");
}

/// The name rule must never accept a name real Git refuses to create: a written
/// custom name that passes it would become `invalid_input` instead of falling back.
#[tokio::test]
async fn the_branch_name_rule_never_accepts_a_name_git_refuses() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    let long = "x".repeat(65);
    let names = [
        "HEAD",
        "head",
        "Head",
        "HEAD/next",
        "main",
        "release/login-42",
        "v1.2",
        "-leading",
        "foo.",
        "foo..bar",
        "foo//bar",
        "foo.lock",
        "a b",
        "a~b",
        "a^b",
        "a:b",
        "a?b",
        "a*b",
        "a[b",
        "a\\b",
        long.as_str(),
    ];
    for name in names {
        if branch_names::is_valid_branch_name(name) {
            assert!(
                git(&repo, &["check-ref-format", "--branch", name])
                    .await
                    .is_ok(),
                "the rule accepted {name:?}, which Git refuses"
            );
        }
    }
    // The reported gap: HEAD passes Git's general ref rules, but no branch may be HEAD.
    assert!(!branch_names::is_valid_branch_name("HEAD"));
}

async fn repo(dir: &Path) -> PathBuf {
    let repo = dir.join("project");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec!["config", "user.email", "t@example.com"],
        vec!["config", "user.name", "T"],
    ] {
        git(&repo, &args).await.unwrap();
    }
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    git(&repo, &["add", "."]).await.unwrap();
    git(&repo, &["commit", "-q", "-m", "first"]).await.unwrap();
    repo
}

#[tokio::test]
async fn subfolder_worktrees_stay_beside_the_primary_clone() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    let child = repo.join("packages/web");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::write(child.join("kept.txt"), "one\n").unwrap();
    git(&repo, &["add", "."]).await.unwrap();
    git(&repo, &["commit", "-qm", "nested"]).await.unwrap();
    let first = create_worktree(&child, "first", &WorktreeOptions::default())
        .await
        .unwrap();
    assert_eq!(
        Path::new(&first.path),
        worktree_path(&repo, "first").unwrap()
    );
    let second = create_worktree(
        &Path::new(&first.path).join("packages/web"),
        "second",
        &WorktreeOptions::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        Path::new(&second.path),
        worktree_path(&repo, "second").unwrap()
    );
    assert!(!repo.join("packages/web-wt").exists());
}

#[tokio::test]
async fn subfolder_diffs_use_repository_paths_but_checkpoints_restore_only_the_selected_tree() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    let child = repo.join("packages/web");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::write(child.join("kept.txt"), "one\n").unwrap();
    git(&repo, &["add", "."]).await.unwrap();
    git(&repo, &["commit", "-qm", "nested"]).await.unwrap();
    let before = snapshot(&child, None, &dir.path().join("before-index"))
        .await
        .unwrap();
    std::fs::write(child.join("kept.txt"), "inside-two\n").unwrap();
    std::fs::write(child.join("new.txt"), "inside-new\n").unwrap();
    std::fs::write(repo.join("a.txt"), "outside-two\n").unwrap();
    std::fs::write(repo.join("outside.txt"), "outside-new\n").unwrap();
    let files = diff(&child, None).await.unwrap();
    for (path, marker) in [
        ("packages/web/kept.txt", "inside-two"),
        ("packages/web/new.txt", "inside-new"),
        ("a.txt", "outside-two"),
        ("outside.txt", "outside-new"),
    ] {
        let file = files
            .iter()
            .find(|file| file.path == path)
            .unwrap_or_else(|| panic!("missing {path}: {files:?}"));
        assert!(
            file.patch.contains(marker),
            "empty or misaddressed patch for {path}"
        );
    }
    let after = snapshot(&child, None, &dir.path().join("after-index"))
        .await
        .unwrap();
    let changes = diff_between(&child, &before, &after).await.unwrap();
    assert_eq!(changes.len(), 2);
    assert!(
        changes
            .iter()
            .all(|file| file.path.starts_with("packages/web/"))
    );
    restore_worktree(&child, &after, &before).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(child.join("kept.txt")).unwrap(),
        "one\n"
    );
    assert!(!child.join("new.txt").exists());
    assert_eq!(
        std::fs::read_to_string(repo.join("a.txt")).unwrap(),
        "outside-two\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("outside.txt")).unwrap(),
        "outside-new\n"
    );
}

#[tokio::test]
async fn restoring_an_empty_subfolder_checkpoint_keeps_the_selected_folder() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    let child = repo.join("empty");
    std::fs::create_dir_all(&child).unwrap();
    let before = snapshot(&child, None, &dir.path().join("before-index"))
        .await
        .unwrap();
    std::fs::write(child.join("added.txt"), "new child file\n").unwrap();
    let after = snapshot(&child, None, &dir.path().join("after-index"))
        .await
        .unwrap();
    let index = git(&repo, &["ls-files", "--stage", "-z"]).await.unwrap();
    restore_worktree(&child, &after, &before).await.unwrap();
    assert!(child.is_dir());
    assert!(!child.join("added.txt").exists());
    assert_eq!(
        git(&repo, &["ls-files", "--stage", "-z"]).await.unwrap(),
        index
    );
    assert!(repo.join("a.txt").is_file());
}

#[tokio::test]
async fn subfolder_ignored_scope_checkpoints_keep_tracked_files() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    let child = repo.join("ignored");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::write(child.join("tracked.txt"), "before\n").unwrap();
    git(&repo, &["add", "."]).await.unwrap();
    git(&repo, &["commit", "-qm", "tracked child"])
        .await
        .unwrap();
    std::fs::write(repo.join(".gitignore"), "ignored/\n").unwrap();
    std::fs::write(child.join("tracked.txt"), "after\n").unwrap();
    std::fs::write(child.join("ignored.txt"), "not captured\n").unwrap();
    let captured = snapshot(&child, None, &dir.path().join("ignored-index"))
        .await
        .unwrap();
    let files = diff_between(&child, "HEAD", &captured).await.unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "ignored/tracked.txt");
    assert!(files[0].patch.contains("after"));
}

#[tokio::test]
async fn an_existing_worktree_elsewhere_is_reused_without_moving_it() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    let earlier = dir.path().join("elsewhere/before");
    std::fs::create_dir_all(earlier.parent().unwrap()).unwrap();
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "earlier",
            earlier.to_str().unwrap(),
        ],
    )
    .await
    .unwrap();
    std::fs::write(earlier.join("kept.txt"), "Uncommitted work\n").unwrap();
    let made = create_worktree(&repo, "fresh", &WorktreeOptions::default())
        .await
        .unwrap();
    assert_eq!(Path::new(&made.path), dir.path().join("project-wt/fresh"));
    let kept = create_worktree(&repo, "before", &WorktreeOptions::default())
        .await
        .unwrap();
    assert_eq!(
        orbyn_util::util::canonicalize(Path::new(&kept.path)).unwrap(),
        orbyn_util::util::canonicalize(&earlier).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(earlier.join("kept.txt")).unwrap(),
        "Uncommitted work\n"
    );
}

#[tokio::test]
async fn worktree_is_a_sibling_and_diff_sees_tracked_and_untracked() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    let worktree = create_worktree(&repo, "fix-bug", &WorktreeOptions::default())
        .await
        .unwrap();
    let path = PathBuf::from(&worktree.path);
    assert_eq!(path, dir.path().join("project-wt").join("fix-bug"));
    assert_eq!(worktree.branch, "feat/fix-bug");
    let again = create_worktree(&repo, "fix-bug", &WorktreeOptions::default())
        .await
        .unwrap();
    assert_eq!(again, worktree, "a registered worktree is reused");

    std::fs::write(path.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(path.join("new file.txt"), "fresh\nlines\n").unwrap();
    let files = diff(&path, Some(&worktree.base)).await.unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path, "a.txt");
    assert_eq!(files[0].status, "modified");
    assert_eq!((files[0].additions, files[0].deletions), (1, 0));
    assert!(files[0].patch.contains("+two"));
    assert_eq!(files[1].path, "new file.txt");
    assert_eq!(files[1].status, "added");
    assert_eq!(files[1].additions, 2);
    assert!(files[1].patch.contains("+fresh"));
}

#[tokio::test]
async fn diff_includes_committed_work_since_the_base() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    let base = text(&git(&repo, &["rev-parse", "HEAD"]).await.unwrap());
    std::fs::write(repo.join("b.txt"), "b\n").unwrap();
    git(&repo, &["add", "."]).await.unwrap();
    git(&repo, &["commit", "-q", "-m", "second"]).await.unwrap();
    let files = diff(&repo, Some(&base)).await.unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, "added");
}

#[tokio::test]
async fn repository_helpers_do_not_run_on_read() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    let marker = dir.path().join("ran");
    let script = dir.path().join("helper.sh");
    std::fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let helper = script.to_string_lossy().into_owned();
    git(&repo, &["config", "diff.external", &helper])
        .await
        .unwrap();
    git(&repo, &["config", "core.fsmonitor", &helper])
        .await
        .unwrap();
    std::fs::write(repo.join("a.txt"), "changed\n").unwrap();
    let files = diff(&repo, None).await.unwrap();
    assert_eq!(files.len(), 1);
    assert!(!marker.exists());
}

mod diff;
mod restore;
