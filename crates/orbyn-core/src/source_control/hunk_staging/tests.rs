use std::path::Path;

use orbyn_contracts::HunkStaging::{self, None as Unstaged, Partial, Staged};

use super::classify;
use crate::source_control::git::{diff, git, staged_diff, unstage_hunk};
use crate::testing::TempDir;

const HEADER: &str = "diff --git a/f b/f\n--- a/f\n+++ b/f\n";

#[test]
fn a_hunk_is_staged_when_the_index_holds_all_its_changed_lines() {
    let working = format!("{HEADER}@@ -1,2 +1,2 @@\n a\n-b\n+B\n@@ -9,1 +9,2 @@\n z\n+new\n");
    let cached = format!("{HEADER}@@ -1,2 +1,2 @@\n a\n-b\n+B\n");
    assert_eq!(classify(&working, &cached), [Staged, Unstaged]);
}

#[test]
fn a_hunk_with_only_some_of_its_lines_staged_is_partial() {
    let working = format!("{HEADER}@@ -1,3 +1,4 @@\n a\n+one\n+two\n c\n");
    let cached = format!("{HEADER}@@ -1,2 +1,3 @@\n a\n+one\n c\n");
    assert_eq!(classify(&working, &cached), [Partial]);
}

#[test]
fn a_repeated_line_is_vouched_for_once_per_staged_copy() {
    let working = format!("{HEADER}@@ -1,1 +1,3 @@\n a\n+x\n+x\n");
    let cached = format!("{HEADER}@@ -1,1 +1,2 @@\n a\n+x\n");
    assert_eq!(classify(&working, &cached), [Partial]);
}

#[test]
fn a_patch_with_no_hunks_has_no_entries() {
    assert!(classify("Binary files a/f and b/f differ\n", "").is_empty());
}

async fn repo(dir: &Path) {
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec!["config", "user.email", "t@example.com"],
        vec!["config", "user.name", "T"],
    ] {
        git(dir, &args).await.unwrap();
    }
    let lines: Vec<String> = (1..=40).map(|n| format!("line {n}")).collect();
    std::fs::write(dir.join("a.txt"), lines.join("\n") + "\n").unwrap();
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    git(dir, &["add", "."]).await.unwrap();
    git(dir, &["commit", "-q", "-m", "first"]).await.unwrap();
}

fn staging(files: &[orbyn_contracts::FileDiff], path: &str) -> Vec<HunkStaging> {
    files
        .iter()
        .find(|file| file.path == path)
        .unwrap()
        .hunk_staging
        .clone()
}

#[tokio::test]
async fn the_working_diff_says_which_hunks_are_staged() {
    let dir = TempDir::new();
    repo(dir.path()).await;
    // Two far-apart edits in a.txt: the first is staged, the second is not. An unstaged edit above the staged one
    // is not made, so the two hunks keep their own lines.
    let edited = std::fs::read_to_string(dir.path().join("a.txt"))
        .unwrap()
        .replace("line 3\n", "THREE\n");
    std::fs::write(dir.path().join("a.txt"), &edited).unwrap();
    git(dir.path(), &["add", "a.txt"]).await.unwrap();
    let edited = edited.replace("line 38\n", "THIRTY-EIGHT\n");
    std::fs::write(dir.path().join("a.txt"), edited).unwrap();
    // b.txt: edited and staged whole; c.txt: untracked.
    std::fs::write(dir.path().join("b.txt"), "b2\n").unwrap();
    git(dir.path(), &["add", "b.txt"]).await.unwrap();
    std::fs::write(dir.path().join("c.txt"), "c\n").unwrap();

    let files = diff(dir.path(), None).await.unwrap();
    assert_eq!(staging(&files, "a.txt"), [Staged, Unstaged]);
    assert_eq!(staging(&files, "b.txt"), [Staged]);
    assert!(
        staging(&files, "c.txt").is_empty(),
        "an untracked file says nothing about staging"
    );
}

#[tokio::test]
async fn nothing_staged_marks_every_hunk_unstaged() {
    let dir = TempDir::new();
    repo(dir.path()).await;
    std::fs::write(dir.path().join("b.txt"), "b2\n").unwrap();
    let files = diff(dir.path(), None).await.unwrap();
    assert_eq!(staging(&files, "b.txt"), [Unstaged]);
}

#[test]
fn a_carriage_return_is_part_of_the_changed_line() {
    let working = format!("{HEADER}@@ -1,1 +1,1 @@\n-old\n+new\n");
    let cached = format!("{HEADER}@@ -1,1 +1,1 @@\n-old\r\n+new\r\n");
    assert_eq!(classify(&working, &cached), [Unstaged]);
}

#[tokio::test]
async fn a_custom_diff_prefix_does_not_hide_a_staged_file() {
    let dir = TempDir::new();
    repo(dir.path()).await;
    git(dir.path(), &["config", "diff.srcPrefix", "old/"])
        .await
        .unwrap();
    git(dir.path(), &["config", "diff.dstPrefix", "new/"])
        .await
        .unwrap();
    std::fs::write(dir.path().join("b.txt"), "b2\n").unwrap();
    git(dir.path(), &["add", "b.txt"]).await.unwrap();
    let files = diff(dir.path(), None).await.unwrap();
    assert_eq!(staging(&files, "b.txt"), [Staged]);
}

/// Two distant hunks that both replace `line 3` and `line 38` text with the same new text are told apart by where they
/// are in the base, so staging one never vouches for the other.
async fn identical_hunks_repo(dir: &Path) {
    repo(dir).await;
    let lines: Vec<String> = (1..=40)
        .map(|n| {
            if n == 3 || n == 38 {
                "old".into()
            } else {
                format!("line {n}")
            }
        })
        .collect();
    std::fs::write(dir.join("a.txt"), lines.join("\n") + "\n").unwrap();
    git(dir, &["commit", "-q", "-am", "old twice"])
        .await
        .unwrap();
}

async fn stage_patch(dir: &Path, base: &str, edited: &str) {
    std::fs::write(dir.join("a.txt"), edited).unwrap();
    git(dir, &["add", "a.txt"]).await.unwrap();
    std::fs::write(dir.join("a.txt"), base).unwrap();
}

#[tokio::test]
async fn identical_replacements_in_distant_hunks_are_matched_by_base_position() {
    for (staged_line, expected) in [(38, [Unstaged, Staged]), (3, [Staged, Unstaged])] {
        let dir = TempDir::new();
        identical_hunks_repo(dir.path()).await;
        let base = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
        let both = base.replace("old\n", "new\n");
        let mut only = base
            .clone()
            .split('\n')
            .map(String::from)
            .collect::<Vec<_>>();
        only[staged_line - 1] = "new".into();
        stage_patch(dir.path(), &both, &only.join("\n")).await;
        let files = diff(dir.path(), None).await.unwrap();
        assert_eq!(
            staging(&files, "a.txt"),
            expected,
            "staged line {staged_line}"
        );
    }
}

#[tokio::test]
async fn an_unstaged_insertion_above_a_staged_hunk_does_not_hide_it() {
    let dir = TempDir::new();
    repo(dir.path()).await;
    let base = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    let staged = base.replace("line 20\n", "TWENTY\n");
    std::fs::write(dir.path().join("a.txt"), &staged).unwrap();
    git(dir.path(), &["add", "a.txt"]).await.unwrap();
    std::fs::write(
        dir.path().join("a.txt"),
        staged.replace("line 2\n", "line 2\ninserted\ninserted too\n"),
    )
    .unwrap();
    let files = diff(dir.path(), None).await.unwrap();
    assert_eq!(staging(&files, "a.txt"), [Unstaged, Staged]);
}

/// Each diff-prefix setting Git offers, applied to a repo whose only edit in b.txt is fully staged.
async fn staged_hunk_under(settings: &[(&str, &str)]) -> Vec<HunkStaging> {
    let dir = TempDir::new();
    repo(dir.path()).await;
    for (key, value) in settings {
        git(dir.path(), &["config", key, value]).await.unwrap();
    }
    std::fs::write(dir.path().join("b.txt"), "b2\n").unwrap();
    git(dir.path(), &["add", "b.txt"]).await.unwrap();
    let files = diff(dir.path(), None).await.unwrap();
    staging(&files, "b.txt")
}

#[tokio::test]
async fn a_custom_src_and_dst_prefix_leave_a_staged_hunk_staged() {
    let settings = [("diff.srcPrefix", "old/"), ("diff.dstPrefix", "new/")];
    assert_eq!(staged_hunk_under(&settings).await, [Staged]);
}

#[tokio::test]
async fn diff_noprefix_leaves_a_staged_hunk_staged() {
    assert_eq!(
        staged_hunk_under(&[("diff.noprefix", "true")]).await,
        [Staged]
    );
}

#[tokio::test]
async fn diff_mnemonic_prefix_leaves_a_staged_hunk_staged() {
    assert_eq!(
        staged_hunk_under(&[("diff.mnemonicPrefix", "true")]).await,
        [Staged]
    );
}

#[tokio::test]
async fn staged_diff_lists_only_staged_hunks_and_unstage_hunk_unstages_one() {
    let dir = TempDir::new();
    repo(dir.path()).await;
    let base = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    let edited = base
        .replace("line 3\n", "THREE\n")
        .replace("line 38\n", "THIRTY-EIGHT\n");
    std::fs::write(dir.path().join("a.txt"), &edited).unwrap();
    git(dir.path(), &["add", "a.txt"]).await.unwrap();
    // Add an unstaged edit on a separate file so staged_diff must ignore unstaged-only files.
    std::fs::write(dir.path().join("b.txt"), "b2\n").unwrap();

    let staged = staged_diff(dir.path()).await.unwrap();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].path, "a.txt");
    assert_eq!(staged[0].hunk_staging, [Staged, Staged]);

    // Unstage only the first hunk from a.txt.
    let mut lines = staged[0].patch.split('\n');
    let mut header = Vec::new();
    let mut first_hunk = Vec::new();
    let mut in_first = false;
    for line in lines.by_ref() {
        if line.starts_with("@@ ") {
            if in_first {
                break;
            }
            in_first = true;
            first_hunk.push(line);
        } else if in_first {
            first_hunk.push(line);
        } else {
            header.push(line);
        }
    }
    let single = format!("{}\n{}\n", header.join("\n"), first_hunk.join("\n"));
    unstage_hunk(dir.path(), "a.txt", &single).await.unwrap();

    let after = staged_diff(dir.path()).await.unwrap();
    assert_eq!(after.len(), 1);
    assert!(!after[0].patch.contains("THREE"));
    assert!(after[0].patch.contains("THIRTY-EIGHT"));
    assert_eq!(after[0].hunk_staging, [Staged]);
    // Working tree file keeps both edits.
    let disk = std::fs::read_to_string(dir.path().join("a.txt")).unwrap();
    assert!(disk.contains("THREE") && disk.contains("THIRTY-EIGHT"));
}

#[tokio::test]
async fn unstage_hunk_rejects_path_traversal_and_mismatched_patch() {
    let dir = TempDir::new();
    repo(dir.path()).await;
    assert!(
        unstage_hunk(
            dir.path(),
            "../secret.txt",
            &format!("{HEADER}@@ -1 +1 @@\n-a\n+b\n")
        )
        .await
        .is_err()
    );
    assert!(
        unstage_hunk(
            dir.path(),
            "a.txt",
            &format!("{HEADER}@@ -1 +1 @@\n-a\n+b\n")
        )
        .await
        .is_err()
    );
    // A two-file unified diff with only one `diff --git` header must be rejected.
    let two_file_bypass = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-line 1\n+LINE 1\n--- a/b.txt\n+++ b/b.txt\n@@ -1 +1 @@\n-b\n+B\n";
    assert!(
        unstage_hunk(dir.path(), "a.txt", two_file_bypass)
            .await
            .is_err()
    );
    // Binary patches and trailing non-hunk lines must be rejected too.
    let binary_patch = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\nGIT binary patch\n@@ -1 +1 @@\n-a\n+b\n";
    assert!(
        unstage_hunk(dir.path(), "a.txt", binary_patch)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn staged_diff_and_unstage_hunk_support_non_ascii_paths_and_no_newline() {
    let dir = TempDir::new();
    repo(dir.path()).await;
    let non_ascii = "café.txt";
    std::fs::write(dir.path().join(non_ascii), "hello").unwrap();
    git(dir.path(), &["add", non_ascii]).await.unwrap();
    let staged = staged_diff(dir.path()).await.unwrap();
    let file = staged.iter().find(|entry| entry.path == non_ascii).unwrap();
    unstage_hunk(dir.path(), non_ascii, &file.patch)
        .await
        .unwrap();
    assert!(staged_diff(dir.path()).await.unwrap().is_empty());
}
