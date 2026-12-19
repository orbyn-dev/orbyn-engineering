use super::*;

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
async fn diff_totals_match_the_patch_diff_without_reading_patches() {
    let dir = TempDir::new();
    let repo = repo(dir.path()).await;
    std::fs::write(repo.join("plain.txt"), "one\n").unwrap();
    std::fs::write(repo.join("gone.txt"), "bye\n").unwrap();
    std::fs::write(repo.join("rename-src.txt"), "alpha\nbravo\n").unwrap();
    std::fs::write(repo.join("binary.dat"), [0u8, 1, 2, 3, 0, 255, 65]).unwrap();
    git(&repo, &["add", "."]).await.unwrap();
    git(&repo, &["commit", "-qm", "before"]).await.unwrap();
    let from = text(&git(&repo, &["rev-parse", "HEAD"]).await.unwrap());
    std::fs::write(repo.join("plain.txt"), "one\ntwo\n").unwrap();
    std::fs::write(repo.join("binary.dat"), [0u8, 9, 9, 0, 1]).unwrap();
    std::fs::remove_file(repo.join("gone.txt")).unwrap();
    git(&repo, &["mv", "rename-src.txt", "rename-dst.txt"])
        .await
        .unwrap();
    std::fs::write(repo.join("added.txt"), "a\nb\n").unwrap();
    git(&repo, &["add", "."]).await.unwrap();
    git(&repo, &["commit", "-qm", "after"]).await.unwrap();
    let to = text(&git(&repo, &["rev-parse", "HEAD"]).await.unwrap());
    orbyn_host::process::reset_spawned_on_this_thread();
    let totals = diff_between_totals(&repo, &from, &to).await.unwrap();
    let totals_spawns = orbyn_host::process::spawned_on_this_thread();
    orbyn_host::process::reset_spawned_on_this_thread();
    let files = diff_between(&repo, &from, &to).await.unwrap();
    let patch_spawns = orbyn_host::process::spawned_on_this_thread();
    let expected = (
        files.iter().map(|file| file.additions).sum::<u32>(),
        files.iter().map(|file| file.deletions).sum::<u32>(),
        files.len() as u32,
    );
    assert_eq!(totals, expected);
    assert!(
        totals_spawns < patch_spawns,
        "totals spawned {totals_spawns} git commands, patches spawned {patch_spawns}"
    );
    assert!(
        files.iter().any(|file| file.path == "binary.dat"),
        "the fixture must include a binary file"
    );
    assert!(files.iter().all(|file| !file.patch.is_empty()));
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
    orbyn_host::process::reset_spawned_on_this_thread();
    let few = diff(&repo, None).await.unwrap();
    let few_spawns = orbyn_host::process::spawned_on_this_thread();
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
    orbyn_host::process::reset_spawned_on_this_thread();
    let many = diff(&repo, None).await.unwrap();
    let many_spawns = orbyn_host::process::spawned_on_this_thread();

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
    orbyn_util::testing::run_git(&repo, &["config", "core.autocrlf", "false"]);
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
    orbyn_util::testing::run_git(&repo, &["config", "diff.noprefix", "true"]);
    orbyn_util::testing::run_git(&repo, &["config", "color.ui", "always"]);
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
    orbyn_util::testing::run_git(&repo, &["config", "diff.opaque.binary", "true"]);
    orbyn_util::testing::run_git(&repo, &["config", "diff.set.binary", "true"]);
    orbyn_util::testing::run_git(&repo, &["config", "diff.unspecified.binary", "true"]);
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
    orbyn_util::testing::run_git(&repo, &["config", "core.autocrlf", "false"]);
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
    orbyn_util::testing::run_git(origin.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(origin.path().join("base.txt"), "base\n").unwrap();
    let commit = |dir: &Path, message: &str| {
        orbyn_util::testing::run_git(dir, &["add", "."]);
        orbyn_util::testing::run_git(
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
    orbyn_util::testing::run_git(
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
