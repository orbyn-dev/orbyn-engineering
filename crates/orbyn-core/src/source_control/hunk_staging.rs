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
pub(crate) fn classify(working: &str, cached: &str) -> Vec<HunkStaging> {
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
pub(crate) fn mark(
    files: &mut [FileDiff],
    cached: &[u8],
    split: fn(&[u8]) -> Vec<&[u8]>,
    names: fn(&[u8], &str) -> bool,
) {
    let chunks = split(cached);
    for file in files {
        if matches!(file.status.as_str(), "renamed" | "copied") {
            continue;
        }
        let staged = chunks
            .iter()
            .copied()
            .find(|chunk| names(chunk, &file.path))
            .map(String::from_utf8_lossy)
            .unwrap_or_default();
        file.hunk_staging = classify(&file.patch, &staged);
    }
}

#[cfg(test)]
mod tests;
