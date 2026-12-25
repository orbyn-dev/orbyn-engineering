use std::path::Path;
use std::process::Stdio;

use orbyn_contracts::FileDiff;

use super::exec::{
    SAFE_CONFIG, checkout_root, checkout_root_hardened, command, git, git_byte_exact, git_hardened,
    git_hardened_raw, git_raw, text,
};
use orbyn_util::error::{CoreError, Result};

/// Check every name in one process; custom drivers and -diff need Git's own classification.
pub(super) async fn untracked_diff_attributes(
    cwd: &Path,
    listing: &[u8],
    paths: &[&[u8]],
) -> Result<Vec<bool>> {
    use tokio::io::AsyncWriteExt;
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    // check-attr prints the same words for boolean states and drivers literally named
    // "set" or "unspecified". If either driver configures binary classification,
    // conservatively let Git resolve the ambiguous value.
    let drivers = git_raw(
        cwd,
        &[
            "config",
            "--name-only",
            "--get-regexp",
            r"^diff\.(set|unspecified)\.binary$",
        ],
    )
    .await?;
    if !drivers.status.success() && drivers.status.code() != Some(1) {
        return Err(CoreError::Git(text(&drivers.stderr)));
    }
    let configured = String::from_utf8_lossy(&drivers.stdout);
    let named_set = configured.lines().any(|name| name == "diff.set.binary");
    let named_unspecified = configured
        .lines()
        .any(|name| name == "diff.unspecified.binary");
    let mut cmd = command(cwd);
    cmd.args(SAFE_CONFIG)
        .args(["check-attr", "-z", "--stdin", "diff"])
        .stdin(Stdio::piped());
    let mut child = orbyn_host::process::ManagedChild::spawn(cmd)
        .map_err(|error| CoreError::Git(format!("Could not run git: {error}")))?;
    let mut stdin = child
        .child_mut()
        .stdin
        .take()
        .ok_or_else(|| CoreError::Git("Could not open git stdin".into()))?;
    let write = async move {
        let result = stdin.write_all(listing).await;
        drop(stdin);
        result
    };
    let (written, output) = tokio::join!(write, child.output());
    written.map_err(|error| CoreError::Git(format!("Could not write git input: {error}")))?;
    let output = output.map_err(|error| CoreError::Git(format!("Could not run git: {error}")))?;
    if !output.status.success() {
        return Err(CoreError::Git(text(&output.stderr)));
    }
    let fields: Vec<_> = output.stdout.split(|byte| *byte == 0).collect();
    if fields.len() != paths.len() * 3 + 1 || fields.last() != Some(&&b""[..]) {
        return Err(CoreError::Git("Invalid git check-attr output".into()));
    }
    paths
        .iter()
        .zip(fields.as_chunks::<3>().0)
        .map(|(path, fields)| {
            if fields[0] != *path || fields[1] != b"diff" {
                return Err(CoreError::Git("Invalid git check-attr output".into()));
            }
            Ok(match fields[2] {
                b"unspecified" => named_unspecified,
                b"set" => named_set,
                _ => true,
            })
        })
        .collect()
}

async fn run_git(cwd: &Path, args: &[&str], hardened: bool) -> Result<Vec<u8>> {
    if hardened {
        git_hardened(cwd, args).await
    } else {
        git(cwd, args).await
    }
}

pub(super) async fn tracked_diff(cwd: &Path, range: &[&str]) -> Result<Vec<FileDiff>> {
    tracked_diff_at_root(&checkout_root(cwd).await?, range).await
}

pub(super) async fn tracked_diff_hardened(cwd: &Path, range: &[&str]) -> Result<Vec<FileDiff>> {
    tracked_diff_with(&checkout_root_hardened(cwd).await?, range, true).await
}

/// Snapshot reads already resolved this checkout to handle untracked files at the same root.
pub(super) async fn tracked_diff_at_root(root: &Path, range: &[&str]) -> Result<Vec<FileDiff>> {
    tracked_diff_with(root, range, false).await
}

async fn tracked_diff_with(cwd: &Path, range: &[&str], hardened: bool) -> Result<Vec<FileDiff>> {
    let mut statuses_args = vec![
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--name-status",
        "-z",
    ];
    statuses_args.extend(range);
    let statuses = run_git(cwd, &statuses_args, hardened).await?;
    let mut numstat_args = vec!["diff", "--no-ext-diff", "--no-textconv", "--numstat", "-z"];
    numstat_args.extend(range);
    let numstat = run_git(cwd, &numstat_args, hardened).await?;
    let counts = parse_numstat(&numstat);
    // One call carries every file's patch. Its headers line up with the status entries only when
    // both reads saw the same files in the same order, so a count or a header that does not match
    // falls back to one call per file, the read this replaces.
    let mut patch_args = vec![
        "-c",
        "core.quotePath=false",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
    ];
    patch_args.extend(range);
    let together = run_git(cwd, &patch_args, hardened).await?;
    let chunks = split_git_patch(&together);
    let entries = parse_name_status(&statuses);
    let batched = chunks.len() == entries.len()
        && entries
            .iter()
            .zip(chunks.iter().copied())
            .all(|((status, path), chunk)| {
                matches!(status.as_str(), "renamed" | "copied") || patch_chunk_is_for(chunk, path)
            });
    let mut files = Vec::with_capacity(entries.len());
    for (at, (status, path)) in entries.into_iter().enumerate() {
        // A rename or copy reads differently when Git limits the diff to the new path, and that is
        // the chart this read has always handed the UI; keep the one call those entries need.
        let renamed = matches!(status.as_str(), "renamed" | "copied");
        let patch = if batched && !renamed {
            String::from_utf8_lossy(chunks[at]).into_owned()
        } else {
            per_file_patch_with(cwd, range, &path, hardened).await?
        };
        let (additions, deletions) = counts.get(&path).copied().unwrap_or((0, 0));
        files.push(FileDiff {
            path,
            status,
            additions,
            deletions,
            patch,
            hunk_staging: Vec::new(),
            repo_id: None,
        });
    }
    Ok(files)
}

/// Lines added, lines removed and files changed between two snapshots, without reading any patch.
pub(super) async fn diff_between_totals(cwd: &Path, range: &[&str]) -> Result<(u32, u32, u32)> {
    let root = checkout_root(cwd).await?;
    let cwd = root.as_path();
    let mut args = vec!["diff", "--no-ext-diff", "--no-textconv", "--numstat", "-z"];
    args.extend(range);
    let numstat = git(cwd, &args).await?;
    let counts = parse_numstat(&numstat);
    let (mut added, mut removed) = (0u32, 0u32);
    for (file_added, file_removed) in counts.values() {
        added = added.saturating_add(*file_added);
        removed = removed.saturating_add(*file_removed);
    }
    Ok((
        added,
        removed,
        u32::try_from(counts.len()).unwrap_or(u32::MAX),
    ))
}

pub async fn per_file_patch_byte_exact(cwd: &Path, range: &[&str], path: &str) -> Result<Vec<u8>> {
    let mut patch_args = vec![
        "diff",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ];
    patch_args.extend(range);
    let literal = format!(":(top,literal){path}");
    patch_args.extend(["--", &literal]);
    git_byte_exact(cwd, &patch_args).await
}

/// One file's patch, the call the batched read replaces: a rename or copy keeps it, and so does
/// any read whose combined patch could not be lined up with the status entries.
#[cfg(test)]
pub(super) async fn per_file_patch(cwd: &Path, range: &[&str], path: &str) -> Result<String> {
    per_file_patch_with(cwd, range, path, false).await
}

async fn per_file_patch_with(
    cwd: &Path,
    range: &[&str],
    path: &str,
    hardened: bool,
) -> Result<String> {
    let mut patch_args = vec![
        "-c",
        "core.quotePath=false",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
    ];
    patch_args.extend(range);
    let literal = format!(":(top,literal){path}");
    patch_args.extend(["--", &literal]);
    Ok(String::from_utf8_lossy(&run_git(cwd, &patch_args, hardened).await?).into_owned())
}

/// A combined patch cut back into one chunk per file, each keeping its own diff --git header.
/// Every hunk line starts with a space, '+', '-' or '\', so only a header starts a line this way.
pub fn split_git_patch(patch: &[u8]) -> Vec<&[u8]> {
    let mut chunks = Vec::new();
    let mut start = None;
    let mut at = 0;
    while at < patch.len() {
        let end = patch[at..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(patch.len(), |offset| at + offset + 1);
        if patch[at..end].starts_with(b"diff --git ") {
            if let Some(begin) = start {
                chunks.push(&patch[begin..at]);
            }
            start = Some(at);
        }
        at = end;
    }
    if let Some(begin) = start {
        chunks.push(&patch[begin..]);
    }
    chunks
}

/// Whether a chunk's header names path on its new side: the default "a/<path> b/<path>", a
/// mnemonic "c/<path> w/<path>", or the no-prefix "<path> <path>" form. The whole header is
/// compared, so the trailing " b/x" of a header for "folder b/x" cannot stand in for "x"; a header
/// that reads two ways is left to the per-file fallback. Renames and copies never reach here, so
/// both sides of the header name the same path.
pub fn patch_chunk_is_for(chunk: &[u8], path: &str) -> bool {
    let Some(header) = chunk.split(|byte| *byte == b'\n').next() else {
        return false;
    };
    let Some(rest) = header.strip_prefix(b"diff --git ") else {
        return false;
    };
    let path = path.as_bytes();
    if rest.first() == Some(&b'"') {
        // The quoted form keeps the path's spaces inside the quotes; unescape it, then compare
        // both complete fields.
        return quoted_header_fields(header).is_some_and(|(source, destination)| {
            header_fields_are_for(&source, &destination, path)
        });
    }
    // An unquoted path can hold spaces, so its two fields cannot be split at a space. Their widths
    // follow from the path itself, and a space has to separate them.
    let fields = if rest.len() == 2 * path.len() + 5 && rest[2 + path.len()] == b' ' {
        Some((&rest[..2 + path.len()], &rest[3 + path.len()..]))
    } else if rest.len() == 2 * path.len() + 1 && rest[path.len()] == b' ' {
        Some((&rest[..path.len()], &rest[path.len() + 1..]))
    } else {
        None
    };
    fields.is_some_and(|(source, destination)| header_fields_are_for(source, destination, path))
}

/// Whether a header's two complete fields name path: both on their own for "diff.noprefix", or both
/// behind a one-byte prefix, the default "a/" and "b/" or a mnemonic pair such as "c/" and "w/".
/// Two equal prefixes can be read as either form, so they are left to the per-file fallback; Git
/// never writes them for a non-rename.
fn header_fields_are_for(source: &[u8], destination: &[u8], path: &[u8]) -> bool {
    if source == path && destination == path {
        return true;
    }
    let (Some((source_prefix, source_path)), Some((destination_prefix, destination_path))) = (
        strip_git_path_prefix(source),
        strip_git_path_prefix(destination),
    ) else {
        return false;
    };
    source_prefix != destination_prefix && source_path == path && destination_path == path
}

/// The one-byte Git diff prefix ("a/", "b/", "c/", "w/") and the path behind it; None when the
/// field carries no such prefix.
fn strip_git_path_prefix(field: &[u8]) -> Option<(u8, &[u8])> {
    (field.len() >= 3 && field[0].is_ascii_alphanumeric() && field[1] == b'/')
        .then(|| (field[0], &field[2..]))
}

/// The two complete paths a quoted diff --git header names, with Git's C-style quoting undone; None
/// when the header is not the quoted form.
fn quoted_header_fields(header: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let rest = header.strip_prefix(b"diff --git ")?;
    let (source, rest) = unquote_git_path(rest)?;
    let rest = rest.strip_prefix(b" ")?;
    if rest.first() == Some(&b'"') {
        let (destination, rest) = unquote_git_path(rest)?;
        return rest.is_empty().then_some((source, destination));
    }
    Some((source, rest.to_vec()))
}

/// Git's quoted path syntax: a leading quote, C-style escapes and octal bytes, then a closing
/// quote. Returns the unescaped bytes and the input after the closing quote.
fn unquote_git_path(input: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let mut rest = input.strip_prefix(b"\"")?;
    let mut path = Vec::new();
    loop {
        let byte = *rest.first()?;
        rest = &rest[1..];
        match byte {
            b'"' => return Some((path, rest)),
            b'\\' => {
                let escape = *rest.first()?;
                rest = &rest[1..];
                match escape {
                    b'n' => path.push(b'\n'),
                    b't' => path.push(b'\t'),
                    b'a' => path.push(0x07),
                    b'b' => path.push(0x08),
                    b'f' => path.push(0x0c),
                    b'r' => path.push(b'\r'),
                    b'v' => path.push(0x0b),
                    b'"' => path.push(b'"'),
                    b'\\' => path.push(b'\\'),
                    b'0'..=b'7' => {
                        let mut value = u32::from(escape - b'0');
                        for _ in 0..2 {
                            let Some(next) = rest.first() else { break };
                            if !(b'0'..=b'7').contains(next) {
                                break;
                            }
                            value = value * 8 + u32::from(next - b'0');
                            rest = &rest[1..];
                        }
                        path.push(u8::try_from(value).ok()?);
                    }
                    _ => return None,
                }
            }
            byte => path.push(byte),
        }
    }
}

/// Outcome of diffing one untracked checkout file under hardened Git.
pub(super) enum UntrackedDiff {
    Diff(FileDiff),
    /// The single untracked file disappeared or could not be diffed while the repository itself
    /// stayed readable, so callers can skip it instead of aborting the whole checkout diff.
    Skipped(String),
}

pub(super) async fn untracked_diff(cwd: &Path, path: &str) -> Result<FileDiff> {
    let Some(patch) = synthesized_untracked_patch(cwd, path) else {
        // A binary, symlinked, oddly named or unreadable file keeps the one Git call this read
        // has always made, so its patch stays byte for byte the one Git writes.
        return git_untracked_diff(cwd, path).await;
    };
    Ok(synthesized_file_diff(path, patch))
}

fn no_index_diff_args(path: &str) -> [&str; 7] {
    let null_device = if cfg!(windows) { "NUL" } else { "/dev/null" };
    [
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-index",
        "--",
        null_device,
        path,
    ]
}

pub(super) async fn untracked_diff_hardened(cwd: &Path, path: &str) -> Result<UntrackedDiff> {
    if let Some(patch) = synthesized_untracked_patch(cwd, path) {
        return Ok(UntrackedDiff::Diff(synthesized_file_diff(path, patch)));
    }
    if let Err(error) = std::fs::symlink_metadata(cwd.join(path))
        && error.kind() == std::io::ErrorKind::NotFound
    {
        if !cwd.is_dir() {
            return Err(CoreError::Git("Checkout directory is unavailable.".into()));
        }
        return Ok(UntrackedDiff::Skipped(error.to_string()));
    }
    let output = git_hardened_raw(cwd, &no_index_diff_args(path)).await?;
    if !matches!(output.status.code(), Some(0 | 1)) {
        let detail = text(&output.stderr);
        if output.status.code().is_none() || !cwd.is_dir() {
            return Err(CoreError::Git(if detail.is_empty() {
                format!("git failed ({})", output.status)
            } else {
                detail
            }));
        }
        return Ok(UntrackedDiff::Skipped(detail));
    }
    Ok(UntrackedDiff::Diff(synthesized_file_diff(
        path,
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )))
}

fn synthesized_file_diff(path: &str, patch: String) -> FileDiff {
    let additions = patch
        .lines()
        .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
        .count() as u32;
    FileDiff {
        path: path.to_owned(),
        status: "added".into(),
        additions,
        deletions: 0,
        patch,
        hunk_staging: Vec::new(),
        repo_id: None,
    }
}

/// Files larger than this keep Git's own patch: the file and its patch would otherwise both sit
/// in memory at file size, and a patch that large is unfit for the Changes read anyway. One Git
/// call answers byte for byte.
pub(super) const MAX_SYNTHESIZED_UNTRACKED_BYTES: u64 = 8 * 1024 * 1024;

/// The patch Git writes for a new file, built from the file's own bytes instead of a run of Git
/// per file. None when Git should answer: a binary file, a symlink, a path Git would quote, a file
/// over the synthesis limit, or a file that cannot be read. Raw bytes go in unchanged, so line
/// endings stay the file's own; the index line Git prints is left out because its hash covers the
/// converted content.
pub(super) fn synthesized_untracked_patch(cwd: &Path, path: &str) -> Option<String> {
    if !path
        .bytes()
        .all(|byte| (b' '..=b'~').contains(&byte) && byte != b'"' && byte != b'\\')
    {
        return None;
    }
    let file = cwd.join(path);
    let metadata = std::fs::symlink_metadata(&file).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_SYNTHESIZED_UNTRACKED_BYTES {
        return None;
    }
    let content = std::fs::read(&file).ok()?;
    if content.contains(&0) {
        return None;
    }
    let mut patch = Vec::new();
    patch.extend_from_slice(b"diff --git a/");
    patch.extend_from_slice(path.as_bytes());
    patch.extend_from_slice(b" b/");
    patch.extend_from_slice(path.as_bytes());
    patch.push(b'\n');
    patch.extend_from_slice(b"new file mode ");
    patch.extend_from_slice(untracked_file_mode(&metadata).as_bytes());
    patch.push(b'\n');
    if content.is_empty() {
        return Some(String::from_utf8_lossy(&patch).into_owned());
    }
    let lines = count_file_lines(&content);
    patch.extend_from_slice(b"--- /dev/null\n+++ b/");
    patch.extend_from_slice(path.as_bytes());
    // Git separates a path that contains a space from the rest of the +++ line with a tab.
    if path.contains(' ') {
        patch.push(b'\t');
    }
    patch.push(b'\n');
    if lines == 1 {
        patch.extend_from_slice(b"@@ -0,0 +1 @@\n");
    } else {
        patch.extend_from_slice(format!("@@ -0,0 +1,{lines} @@\n").as_bytes());
    }
    for line in content.split_inclusive(|byte| *byte == b'\n') {
        patch.push(b'+');
        patch.extend_from_slice(line);
    }
    if !content.ends_with(b"\n") {
        // The marker is a line of its own after the added line's terminator.
        patch.push(b'\n');
        patch.extend_from_slice(b"\\ No newline at end of file\n");
    }
    Some(String::from_utf8_lossy(&patch).into_owned())
}

pub(super) fn count_file_lines(content: &[u8]) -> usize {
    if content.is_empty() {
        return 0;
    }
    let newlines = content.iter().filter(|byte| **byte == b'\n').count();
    newlines + usize::from(!content.ends_with(b"\n"))
}

/// The file mode Git records for a new file: only the owner's execute bit changes it.
#[cfg(unix)]
fn untracked_file_mode(metadata: &std::fs::Metadata) -> &'static str {
    use std::os::unix::fs::PermissionsExt;
    if metadata.permissions().mode() & 0o100 != 0 {
        "100755"
    } else {
        "100644"
    }
}

#[cfg(not(unix))]
fn untracked_file_mode(_metadata: &std::fs::Metadata) -> &'static str {
    "100644"
}

/// One new file through Git, for the cases the synthesis cannot reproduce byte for byte.
pub(super) async fn git_untracked_diff(cwd: &Path, path: &str) -> Result<FileDiff> {
    // `--no-index` exits 1 when files differ, which is the expected case, and 0 when an empty
    // file compares equal to the null device.
    let output = git_raw(cwd, &no_index_diff_args(path)).await?;
    if !matches!(output.status.code(), Some(0 | 1)) {
        return Err(CoreError::Git(text(&output.stderr)));
    }
    Ok(synthesized_file_diff(
        path,
        String::from_utf8_lossy(&output.stdout).into_owned(),
    ))
}

pub(super) fn parse_name_status(bytes: &[u8]) -> Vec<(String, String)> {
    let mut fields = bytes
        .split(|byte| *byte == 0)
        .map(|field| String::from_utf8_lossy(field).into_owned());
    let mut entries = Vec::new();
    while let Some(status) = fields.next() {
        if status.is_empty() {
            continue;
        }
        let renamed = status.starts_with('R') || status.starts_with('C');
        let Some(mut path) = fields.next() else {
            break;
        };
        if renamed && let Some(new_path) = fields.next() {
            path = new_path;
        }
        let name = match status.chars().next() {
            Some('A') => "added",
            Some('D') => "deleted",
            Some('R') => "renamed",
            Some('C') => "copied",
            _ => "modified",
        };
        entries.push((name.to_owned(), path));
    }
    entries
}

/// `git diff --numstat -z`: a rename puts its two paths in separate fields.
pub(super) fn parse_numstat(bytes: &[u8]) -> std::collections::HashMap<String, (u32, u32)> {
    let mut counts = std::collections::HashMap::new();
    let mut fields = bytes.split(|byte| *byte == 0);
    while let Some(field) = fields.next() {
        let line = String::from_utf8_lossy(field);
        let mut parts = line.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let added = added.parse().unwrap_or(0);
        let deleted = deleted.parse().unwrap_or(0);
        let path = if path.is_empty() {
            let _old = fields.next();
            fields
                .next()
                .map(|new| String::from_utf8_lossy(new).into_owned())
                .unwrap_or_default()
        } else {
            path.to_owned()
        };
        counts.insert(path, (added, deleted));
    }
    counts
}
