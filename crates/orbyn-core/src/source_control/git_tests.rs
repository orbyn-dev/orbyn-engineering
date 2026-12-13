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

use super::*;
use crate::testing::TempDir;

#[tokio::test]
async fn only_the_byte_exact_helper_carries_the_crew_flags() {
    let dir = TempDir::new();
    crate::testing::run_git(dir.path(), &["init", "-q"]);
    for (key, value) in [
        ("core.autocrlf", "true"),
        ("core.safecrlf", "true"),
        ("core.untrackedCache", "true"),
    ] {
        crate::testing::run_git(dir.path(), &["config", key, value]);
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
        crate::testing::run_git(root, args);
    }
    std::fs::write(root.join("f.txt"), "a\nb\n").unwrap();
    crate::testing::run_git(root, &["add", "f.txt"]);
    crate::testing::run_git(root, &["commit", "-qm", "one"]);
    // The checkout now holds CRLF bytes where the index holds LF, as `core.autocrlf=true` leaves it.
    std::fs::write(root.join("f.txt"), "a\r\nb\r\n").unwrap();
    std::fs::remove_file(root.join(".git/index")).unwrap();
    crate::testing::run_git(root, &["read-tree", "HEAD"]);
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
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !ready.exists() {
            assert!(
                !task.is_finished(),
                "Git fixture exited before its handshake"
            );
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let escaped = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !escaped.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(escaped.is_err(), "Git's descendant survived cancellation");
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
        crate::util::canonicalize(Path::new(&kept.path)).unwrap(),
        crate::util::canonicalize(&earlier).unwrap()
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

/// The read the batched tracked diff replaces: one Git call per file. It proves the entries
/// keep their order, status, counts and exact patches.
async fn per_file_tracked_diff(cwd: &Path, range: &[&str]) -> Vec<FileDiff> {
    let root = checkout_root(cwd).await.unwrap();
    let cwd = root.as_path();
    let mut statuses_args = vec![
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--name-status",
        "-z",
    ];
    statuses_args.extend(range);
    let statuses = git(cwd, &statuses_args).await.unwrap();
    let mut numstat_args = vec!["diff", "--no-ext-diff", "--no-textconv", "--numstat", "-z"];
    numstat_args.extend(range);
    let counts = parse_numstat(&git(cwd, &numstat_args).await.unwrap());
    let mut files = Vec::new();
    for (status, path) in parse_name_status(&statuses) {
        let (additions, deletions) = counts.get(&path).copied().unwrap_or((0, 0));
        files.push(FileDiff {
            patch: per_file_patch(cwd, range, &path).await.unwrap(),
            path,
            status,
            additions,
            deletions,
            hunk_staging: Vec::new(),
            repo_id: None,
        });
    }
    files
}

#[tokio::test]
async fn tracked_patches_stay_identical_to_one_git_call_per_file() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    std::fs::create_dir_all(repo.join("dir with space")).unwrap();
    for (path, content) in [
        ("plain.txt", "one\n"),
        ("binary.dat", "not yet"),
        ("unicodé.txt", "u\n"),
        ("gone.txt", "bye\n"),
        ("rename-src.txt", "alpha\nbravo\ncharlie\n"),
        ("dir with space/nested.txt", "n\n"),
        ("splitter.txt", "start\n"),
        ("noeol.txt", "one\ntwo"),
        ("empty.txt", "e\n"),
    ] {
        std::fs::write(repo.join(path), content).unwrap();
    }
    std::fs::write(repo.join("binary.dat"), [0u8, 1, 2, 3, 0, 255, 65]).unwrap();
    git(&repo, &["add", "."]).await.unwrap();
    git(&repo, &["commit", "-qm", "before"]).await.unwrap();

    std::fs::write(repo.join("plain.txt"), "one\ntwo\n").unwrap();
    std::fs::write(repo.join("binary.dat"), [0u8, 9, 9, 0, 1]).unwrap();
    std::fs::remove_file(repo.join("gone.txt")).unwrap();
    // The new line looks like a file header but starts with '+' inside the hunk.
    std::fs::write(
        repo.join("splitter.txt"),
        "start\ndiff --git a/fake b/fake\n",
    )
    .unwrap();
    std::fs::write(repo.join("noeol.txt"), "one\ntwo\n").unwrap();
    std::fs::write(repo.join("empty.txt"), "").unwrap();
    std::fs::write(repo.join("dir with space/nested.txt"), "n\nmore\n").unwrap();
    std::fs::write(repo.join("unicodé.txt"), "u\nmore\n").unwrap();
    git(&repo, &["mv", "rename-src.txt", "rename-dst.txt"])
        .await
        .unwrap();
    std::fs::write(repo.join("staged-add.txt"), "added\n").unwrap();
    git(&repo, &["add", "staged-add.txt"]).await.unwrap();

    let batched = tracked_diff(&repo, &["HEAD"]).await.unwrap();
    let expected = per_file_tracked_diff(&repo, &["HEAD"]).await;
    assert_eq!(batched, expected);
    assert!(
        batched.iter().any(|file| file.status == "renamed"),
        "the fixture must exercise the rename fallback"
    );
    assert!(
        batched.iter().any(|file| file.path == "unicodé.txt"),
        "the fixture must exercise a quoted header"
    );
}

#[tokio::test]
async fn a_diff_read_spawns_the_same_number_of_commands_for_one_file_and_many() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    std::fs::create_dir_all(repo.join("tracked")).unwrap();
    for at in 0..20 {
        std::fs::write(repo.join(format!("tracked/file-{at:02}.txt")), "one\n").unwrap();
    }
    git(&repo, &["add", "tracked"]).await.unwrap();
    git(&repo, &["commit", "-qm", "tracked"]).await.unwrap();

    std::fs::write(repo.join("tracked/file-00.txt"), "two\n").unwrap();
    std::fs::write(repo.join("single-untracked.txt"), "one\n").unwrap();
    crate::host::process::reset_spawned_on_this_thread();
    let few = diff(&repo, None).await.unwrap();
    let few_spawns = crate::host::process::spawned_on_this_thread();
    assert_eq!(few.len(), 2);

    std::fs::create_dir_all(repo.join("bulk")).unwrap();
    for at in 0..40 {
        std::fs::write(
            repo.join(format!("bulk/file-{at:03}.txt")),
            format!("marker {at}\n"),
        )
        .unwrap();
    }
    for at in 1..20 {
        std::fs::write(repo.join(format!("tracked/file-{at:02}.txt")), "two\n").unwrap();
    }
    crate::host::process::reset_spawned_on_this_thread();
    let many = diff(&repo, None).await.unwrap();
    let many_spawns = crate::host::process::spawned_on_this_thread();

    assert_eq!(many.len(), 1 + 20 + 40);
    let bulk = many
        .iter()
        .find(|file| file.path == "bulk/file-000.txt")
        .unwrap();
    assert_eq!(bulk.status, "added");
    assert_eq!(bulk.additions, 1);
    assert!(bulk.patch.contains("+marker 0"));
    assert_eq!(
        many_spawns, few_spawns,
        "the diff read must not start more programs as the change grows"
    );
    // Eight programs for the working diff and one more for the staged read that says which hunks are staged.
    assert!(
        many_spawns <= 9,
        "the diff read spawned {many_spawns} programs for 60 files"
    );
}

#[tokio::test]
async fn untracked_patches_stay_identical_to_git_apart_from_the_index_line() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    // Read the files as raw bytes, which is what Git does without line-ending conversion.
    crate::testing::run_git(&repo, &["config", "core.autocrlf", "false"]);
    for (path, content) in [
        ("plain.txt", b"one\ntwo\n".to_vec()),
        ("single.txt", b"only\n".to_vec()),
        ("noeol.txt", b"alpha\nbeta".to_vec()),
        ("empty.txt", Vec::new()),
        ("blank-lines.txt", b"a\n\n\nb\n".to_vec()),
        ("crlf.txt", b"one\r\ntwo\r\n".to_vec()),
        ("space name.txt", b"space\n".to_vec()),
        ("splitter.txt", b"x\ndiff --git a/fake b/fake\n".to_vec()),
        ("plusplus.txt", b"++line\n".to_vec()),
    ] {
        std::fs::write(repo.join(path), content).unwrap();
    }
    let files = diff(&repo, None).await.unwrap();
    // A developer's global Git config changes the reference patch without changing the
    // file: diff.noprefix drops the a//b/ prefixes that synthesis always writes, and
    // color.ui=always adds escape bytes. Set both on this repository so the reference
    // command below has to pin the compared shape itself.
    crate::testing::run_git(&repo, &["config", "diff.noprefix", "true"]);
    crate::testing::run_git(&repo, &["config", "color.ui", "always"]);
    for (path, content) in [
        ("plain.txt", b"one\ntwo\n".to_vec()),
        ("single.txt", b"only\n".to_vec()),
        ("noeol.txt", b"alpha\nbeta".to_vec()),
        ("empty.txt", Vec::new()),
        ("blank-lines.txt", b"a\n\n\nb\n".to_vec()),
        ("crlf.txt", b"one\r\ntwo\r\n".to_vec()),
        ("space name.txt", b"space\n".to_vec()),
        ("splitter.txt", b"x\ndiff --git a/fake b/fake\n".to_vec()),
        ("plusplus.txt", b"++line\n".to_vec()),
    ] {
        let file = files.iter().find(|file| file.path == path).unwrap();
        let output = git_raw(
            &repo,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "--no-index",
                "--",
                null_device(),
                path,
            ],
        )
        .await
        .unwrap();
        assert_eq!(output.status.code(), Some(1), "git --no-index {path}");
        assert_eq!(
            file.patch.as_bytes(),
            without_index_line(&output.stdout),
            "{path}"
        );
        if path != "plusplus.txt" {
            assert_eq!(
                file.additions as usize,
                count_file_lines(&content),
                "{path}"
            );
        }
    }
}

#[tokio::test]
async fn untracked_diff_respects_binary_diff_attributes() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    std::fs::write(
        repo.join(".gitattributes"),
        "*.bin -diff\n*.custom diff=opaque\n*.namedset diff=set\n*.namedunspecified diff=unspecified\n",
    )
    .unwrap();
    crate::testing::run_git(&repo, &["config", "diff.opaque.binary", "true"]);
    crate::testing::run_git(&repo, &["config", "diff.set.binary", "true"]);
    crate::testing::run_git(&repo, &["config", "diff.unspecified.binary", "true"]);
    for path in [
        "plain.bin",
        "named.custom",
        "x.namedset",
        "x.namedunspecified",
        "ordinary.txt",
    ] {
        std::fs::write(repo.join(path), "plain text without NUL\n").unwrap();
    }
    let files = diff(&repo, None).await.unwrap();
    for path in [
        "plain.bin",
        "named.custom",
        "x.namedset",
        "x.namedunspecified",
    ] {
        let file = files.iter().find(|file| file.path == path).unwrap();
        let expected = git_untracked_diff(&repo, path).await.unwrap();
        assert!(expected.patch.contains("Binary files"), "{path}");
        assert_eq!(file.patch, expected.patch, "{path}");
        assert_eq!(file.additions, 0, "{path}");
    }
    assert!(
        files
            .iter()
            .find(|file| file.path == "ordinary.txt")
            .unwrap()
            .patch
            .contains("+plain text")
    );
}

#[tokio::test]
async fn binary_and_quoted_untracked_files_keep_gits_own_patch() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    crate::testing::run_git(&repo, &["config", "core.autocrlf", "false"]);
    std::fs::write(repo.join("binary.dat"), [0u8, 1, 2, 3, 0, 255]).unwrap();
    std::fs::write(repo.join("unicodé.txt"), "u\n").unwrap();
    let files = diff(&repo, None).await.unwrap();
    for path in ["binary.dat", "unicodé.txt"] {
        let file = files.iter().find(|file| file.path == path).unwrap();
        let output = git_raw(
            &repo,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-index",
                "--",
                null_device(),
                path,
            ],
        )
        .await
        .unwrap();
        assert_eq!(
            file.patch,
            String::from_utf8_lossy(&output.stdout),
            "{path} must keep Git's own patch"
        );
    }
}

#[test]
fn an_untracked_file_over_the_synthesis_limit_keeps_gits_own_patch() {
    let dir = TempDir::new();
    let file = dir.path().join("large.txt");
    std::fs::write(&file, vec![b'a'; MAX_SYNTHESIZED_UNTRACKED_BYTES as usize]).unwrap();
    assert!(
        synthesized_untracked_patch(dir.path(), "large.txt").is_some(),
        "a file at the limit is still synthesized"
    );
    let mut append = std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .unwrap();
    std::io::Write::write_all(&mut append, b"a").unwrap();
    assert!(
        synthesized_untracked_patch(dir.path(), "large.txt").is_none(),
        "a file over the limit keeps Git's own patch"
    );
}

fn without_index_line(patch: &[u8]) -> Vec<u8> {
    patch
        .split_inclusive(|byte| *byte == b'\n')
        .filter(|line| !line.starts_with(b"index "))
        .flatten()
        .copied()
        .collect()
}

fn null_device() -> &'static str {
    if cfg!(windows) { "NUL" } else { "/dev/null" }
}

#[test]
fn a_combined_patch_splits_only_at_file_headers() {
    let patch = b"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-old\n+diff --git a/fake b/fake\ndiff --git \"a/unicod\\303\\251.txt\" \"b/unicod\\303\\251.txt\"\nnew file mode 100644\n";
    let chunks = split_git_patch(patch);
    assert_eq!(chunks.len(), 2);
    assert!(chunks[0].ends_with(b"+diff --git a/fake b/fake\n"));
    assert!(patch_chunk_is_for(chunks[0], "a.txt"));
    assert!(patch_chunk_is_for(chunks[1], "unicodé.txt"));
    assert!(!patch_chunk_is_for(chunks[1], "a.txt"));
}

#[test]
fn a_header_must_name_the_whole_path() {
    let header = |line: &str| format!("{line}\n").into_bytes();
    // The trailing " b/x" belongs to the path "folder b/x", not to "x".
    let spaced = header("diff --git a/folder b/x b/folder b/x");
    assert!(patch_chunk_is_for(&spaced, "folder b/x"));
    assert!(!patch_chunk_is_for(&spaced, "x"));
    // A one-letter first component is not a prefix when the header carries none.
    let bare = header("diff --git x/file x/file");
    assert!(patch_chunk_is_for(&bare, "x/file"));
    assert!(!patch_chunk_is_for(&bare, "file"));
    // Behind the default prefixes the same path still matches.
    assert!(patch_chunk_is_for(
        &header("diff --git a/x/file b/x/file"),
        "x/file"
    ));
    // Mnemonic prefixes are understood, and both sides must name the path.
    assert!(patch_chunk_is_for(
        &header("diff --git c/plain.txt w/plain.txt"),
        "plain.txt"
    ));
    assert!(!patch_chunk_is_for(
        &header("diff --git c/plain.txt w/other.txt"),
        "plain.txt"
    ));
}

#[test]
fn purposes_are_slugs() {
    assert!(valid_purpose("fix-bug-2"));
    assert!(!valid_purpose("../escape"));
    assert!(!valid_purpose("-flag"));
    assert!(!valid_purpose(""));
    assert!(!valid_purpose("Upper"));
}

#[test]
fn name_status_handles_renames() {
    let raw = b"M\0a.txt\0R100\0old.txt\0new.txt\0A\0c.txt\0";
    assert_eq!(
        parse_name_status(raw),
        [
            ("modified".to_owned(), "a.txt".to_owned()),
            ("renamed".to_owned(), "new.txt".to_owned()),
            ("added".to_owned(), "c.txt".to_owned()),
        ]
    );
}

/// A reused checkout records the base this call admits, and nothing else: the origin preference
/// decides where a *new* checkout starts, so a reused one keeps the commit it forked at instead of
/// a head it never picked up.
#[tokio::test]
async fn a_reused_worktree_keeps_its_fork_point_when_no_base_was_named() {
    let origin = TempDir::new();
    crate::testing::run_git(origin.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(origin.path().join("base.txt"), "base\n").unwrap();
    let commit = |dir: &Path, message: &str| {
        crate::testing::run_git(dir, &["add", "."]);
        crate::testing::run_git(
            dir,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.test",
                "commit",
                "-q",
                "-m",
                message,
            ],
        );
    };
    commit(origin.path(), "base");
    let holder = TempDir::new();
    let clone = holder.path().join("project");
    crate::testing::run_git(
        holder.path(),
        &[
            "clone",
            "-q",
            origin.path().to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    let options = WorktreeOptions {
        from_origin: true,
        ..WorktreeOptions::default()
    };
    let made = create_worktree(&clone, "first", &options).await.unwrap();
    let forked = text(&git(&clone, &["rev-parse", "HEAD"]).await.unwrap());
    assert_eq!(
        made.base, forked,
        "a new checkout starts where the origin's default branch is"
    );
    // The origin moves on, and the checkout stays where it was.
    std::fs::write(origin.path().join("next.txt"), "next\n").unwrap();
    commit(origin.path(), "next");
    let advanced = text(&git(origin.path(), &["rev-parse", "main"]).await.unwrap());
    assert_ne!(advanced, forked, "the origin really moved");
    let reused = create_worktree(&clone, "first", &options).await.unwrap();
    assert_eq!(reused.path, made.path, "the registered checkout is reused");
    assert_eq!(
        reused.base, forked,
        "the reused checkout keeps its fork point, not the origin head {advanced}"
    );
}
