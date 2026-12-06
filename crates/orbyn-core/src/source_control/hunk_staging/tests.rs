use std::path::Path;

use orbyn_contracts::HunkStaging::{self, None as Unstaged, Partial, Staged};

use super::classify;
use crate::source_control::git::{diff, git};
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
