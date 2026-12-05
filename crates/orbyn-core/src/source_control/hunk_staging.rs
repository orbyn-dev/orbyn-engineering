//! Which hunks of a working diff are already in the index.
//!
//! The working diff is `git diff <base>`: the checkout against the base, staged and unstaged changes together. The
//! index's own changes are `git diff --cached <base>`. A hunk of the first is staged to the extent that its changed
//! lines are among the second's. Lines are compared by text and sign, not by position: an unstaged edit above a staged
//! hunk moves it, so its header numbers differ between the two diffs while its changed lines do not.
//!
//! A repeated line is counted, not just looked up: each changed line in the index can vouch for one working line only.

use std::collections::HashMap;

use orbyn_contracts::{FileDiff, HunkStaging};

/// The changed lines (`+` and `-`, sign kept) of each hunk of one file's patch, in order. A header before the first
/// hunk, context lines and "\ No newline at end of file" markers are not changes.
fn changed_lines(patch: &str) -> Vec<Vec<&str>> {
    let mut hunks: Vec<Vec<&str>> = Vec::new();
    // Split on '\n' only: `lines()` would also drop the '\r' that is part of a changed line's text.
    for line in patch.split('\n') {
        if line.starts_with("@@ ") {
            hunks.push(Vec::new());
        } else if let Some(hunk) = hunks.last_mut()
            && (line.starts_with('+') || line.starts_with('-'))
        {
            hunk.push(line);
        }
    }
    hunks
}

/// One entry per hunk of `working`: staged when every changed line is also in `cached`, none when no changed line is,
/// partial for a mix. A patch with no hunks (a binary file, a mode change) has no entries.
pub(crate) fn classify(working: &str, cached: &str) -> Vec<HunkStaging> {
    let mut available: HashMap<&str, usize> = HashMap::new();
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
