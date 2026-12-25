//! Which hunks of a working diff are already in the index.
//!
//! The working diff is `git diff <base>`: the checkout against the base, staged and unstaged changes together. The
//! index's own changes are `git diff --cached <base>`. A hunk of the first is staged to the extent that its changed
//! lines are among the second's. Lines are compared by text, sign and base position. Both diffs read the same base, so a
//! line's base position is the same in each; the working-tree numbers are not, since an unstaged edit above a staged hunk
//! moves it. The base position tells apart identical edits in distant hunks.
//!
//! A repeated line is counted, not just looked up: each changed line in the index can vouch for one working line only.

use std::collections::HashMap;

use orbyn_contracts::{FileDiff, HunkStaging};

/// The first base line a hunk header's old side covers (`-a,b`): `a`, or the line after `a` when the side is empty.
fn old_start(header: &str) -> usize {
    let old = header.split_whitespace().nth(1).unwrap_or("");
    let mut parts = old.trim_start_matches('-').split(',');
    let start: usize = parts.next().and_then(|n| n.parse().ok()).unwrap_or(1);
    let count: usize = parts.next().and_then(|n| n.parse().ok()).unwrap_or(1);
    if count == 0 { start + 1 } else { start }
}

/// The changed lines (`+` and `-`, sign kept) of each hunk of one file's patch, in order, each with its base position:
/// a `-` line's own base line number, a `+` line's base line where its run of changes starts. A header before the first
/// hunk, context lines and "\ No newline at end of file" markers are not changes.
fn changed_lines(patch: &str) -> Vec<Vec<(&str, usize)>> {
    let mut hunks: Vec<Vec<(&str, usize)>> = Vec::new();
    let mut cursor = 0;
    let mut run_start = 0;
    let mut in_run = false;
    // Split on '\n' only: `lines()` would also drop the '\r' that is part of a changed line's text.
    for line in patch.split('\n') {
        if line.starts_with("@@ ") {
            hunks.push(Vec::new());
            cursor = old_start(line);
            in_run = false;
        } else if let Some(hunk) = hunks.last_mut() {
            if line.starts_with('+') || line.starts_with('-') {
                if !in_run {
                    run_start = cursor;
                    in_run = true;
                }
                if line.starts_with('-') {
                    hunk.push((line, cursor));
                    cursor += 1;
                } else {
                    hunk.push((line, run_start));
                }
            } else if line.starts_with(' ') {
                cursor += 1;
                in_run = false;
            }
        }
    }
    hunks
}

/// One entry per hunk of `working`: staged when every changed line is also in `cached`, none when no changed line is,
/// partial for a mix. A patch with no hunks (a binary file, a mode change) has no entries.
pub fn classify(working: &str, cached: &str) -> Vec<HunkStaging> {
    let mut available: HashMap<(&str, usize), usize> = HashMap::new();
    for line in changed_lines(cached).into_iter().flatten() {
        *available.entry(line).or_default() += 1;
    }
    changed_lines(working)
        .into_iter()
        .map(|hunk| {
            let mut matched = 0;
            for line in &hunk {
                if let Some(left) = available.get_mut(line)
                    && *left > 0
                {
                    *left -= 1;
                    matched += 1;
                }
            }
            if matched == 0 {
                HunkStaging::None
            } else if matched == hunk.len() {
                HunkStaging::Staged
            } else {
                HunkStaging::Partial
            }
        })
        .collect()
}

/// Fills `hunk_staging` of each file from the index's combined patch. A file the index patch does not name (nothing of it
/// is staged) gets `None` for every hunk; a rename or copy, whose header names two paths, is left empty.
pub fn mark(
    files: &mut [FileDiff],
    cached: &[u8],
    split: fn(&[u8]) -> Vec<&[u8]>,
    names: fn(&[u8], &str) -> bool,
) {
    let chunks = split(cached);
    let mut by_path = HashMap::<_, Vec<_>>::with_capacity(chunks.len());
    let mut fallback: Vec<(usize, &[u8])> = Vec::new();
    for (idx, chunk) in chunks.into_iter().enumerate() {
        match crate::git::patch_chunk_path(chunk) {
            Some(path) => by_path.entry(path).or_default().push((idx, chunk)),
            None => fallback.push((idx, chunk)),
        }
    }
    for file in files {
        if matches!(file.status.as_str(), "renamed" | "copied") {
            continue;
        }
        let indexed = by_path
            .get(file.path.as_bytes())
            .and_then(|list| list.iter().copied().find(|(_, c)| names(c, &file.path)));
        let unindexed = fallback.iter().copied().find(|(_, c)| names(c, &file.path));
        let chosen = match (indexed, unindexed) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a.1 } else { b.1 }),
            (Some(a), None) => Some(a.1),
            (None, Some(b)) => Some(b.1),
            (None, None) => None,
        };
        let staged = chosen.map(String::from_utf8_lossy).unwrap_or_default();
        file.hunk_staging = classify(&file.patch, &staged);
    }
}

#[cfg(test)]
mod mark_tests {
    use super::*;
    use crate::git::{patch_chunk_is_for, split_git_patch};
    use orbyn_contracts::HunkStaging;

    fn file(path: &str, status: &str, patch: &str) -> FileDiff {
        FileDiff {
            path: path.into(),
            status: status.into(),
            additions: 1,
            deletions: 0,
            patch: patch.into(),
            hunk_staging: Vec::new(),
            repo_id: None,
        }
    }

    #[test]
    fn quoted_paths_need_at_most_one_name_check_per_file() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CHECKS: AtomicUsize = AtomicUsize::new(0);
        let patch = "@@ -1 +1 @@\n-old\n+new\n";
        let mut cached = String::new();
        let mut files = Vec::new();
        for i in 0..32 {
            cached.push_str(&format!(
                "diff --git \"a/caf\\303\\251-{i}\" \"b/caf\\303\\251-{i}\"\n{patch}"
            ));
            files.push(file(&format!("café-{i}"), "modified", patch));
        }
        files.reverse();
        mark(
            &mut files,
            cached.as_bytes(),
            split_git_patch,
            |chunk, path| {
                CHECKS.fetch_add(1, Ordering::Relaxed);
                patch_chunk_is_for(chunk, path)
            },
        );
        assert!(
            files
                .iter()
                .all(|f| f.hunk_staging == [HunkStaging::Staged])
        );
        let checks = CHECKS.load(Ordering::Relaxed);
        assert!(
            checks <= files.len(),
            "{checks} checks for {} files",
            files.len()
        );
    }

    #[test]
    fn mixed_quoting_preserves_first_match_and_full_paths() {
        let patch = "@@ -1 +1 @@\n-old\n+new\n";
        let other = "@@ -1 +1 @@\n-old\n+other\n";
        let quoted = r#"diff --git "c/caf\303\251 b/x" "w/caf\303\251 b/x""#;
        let plain = "diff --git café b/x café b/x";
        for (first, second) in [(quoted, plain), (plain, quoted)] {
            let cached = format!("{first}\n{patch}{second}\n{other}");
            let mut files = [
                file("café b/x", "modified", patch),
                file("x", "modified", patch),
            ];
            mark(
                &mut files,
                cached.as_bytes(),
                split_git_patch,
                patch_chunk_is_for,
            );
            assert_eq!(files[0].hunk_staging, [HunkStaging::Staged]);
            assert_eq!(files[1].hunk_staging, [HunkStaging::None]);
        }
    }

    #[test]
    fn mark_indexes_headers_preserves_first_duplicate_and_skips_renames() {
        let h_a = "diff --git a/a b.txt b/a b.txt\n@@ -1 +1 @@\n-old\n+new\n";
        let h_a_dup = "diff --git a/a b.txt b/a b.txt\n@@ -1 +1 @@\n-old\n+other\n";
        let h_q =
            "diff --git \"a/caf\\303\\251.txt\" \"b/caf\\303\\251.txt\"\n@@ -1 +1 @@\n-x\n+y\n";
        let cached = format!("{h_a}{h_a_dup}{h_q}");
        let mut files = vec![
            file("a b.txt", "modified", h_a),
            file("café.txt", "modified", h_q),
            file("moved.txt", "renamed", h_a),
            file("missing.txt", "modified", h_a),
        ];
        mark(
            &mut files,
            cached.as_bytes(),
            split_git_patch,
            patch_chunk_is_for,
        );
        assert_eq!(files[0].hunk_staging, [HunkStaging::Staged]);
        assert_eq!(files[1].hunk_staging, [HunkStaging::Staged]);
        assert!(files[2].hunk_staging.is_empty());
        assert_eq!(files[3].hunk_staging, [HunkStaging::None]);
    }
}

#[cfg(test)]
mod tests;
