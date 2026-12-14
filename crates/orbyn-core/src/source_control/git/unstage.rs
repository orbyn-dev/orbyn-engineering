use std::path::Path;
use std::process::Stdio;

use super::exec::{BYTE_EXACT, SAFE_CONFIG, checkout_root, command, text};
use crate::error::{CoreError, Result};

fn valid_repo_relative_path(path: &str) -> bool {
    if path.is_empty() || path.contains(['\0', '\r', '\n']) {
        return false;
    }
    if path.starts_with(['/', '\\']) || path.as_bytes().get(1) == Some(&b':') {
        return false;
    }
    !path
        .split(['/', '\\'])
        .any(|part| part.is_empty() || part == "." || part == "..")
}

fn parse_hunk_range(token: &str, prefix: char) -> Option<usize> {
    let rest = token.strip_prefix(prefix)?;
    match rest.split_once(',') {
        Some((start, count)) => {
            if start.parse::<usize>().is_err() {
                return None;
            }
            count.parse::<usize>().ok()
        }
        None => rest.parse::<usize>().ok().map(|_| 1),
    }
}

fn parse_hunk_header(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("@@ ")?;
    let (ranges, _) = rest.split_once(" @@")?;
    let mut parts = ranges.split_whitespace();
    let old = parse_hunk_range(parts.next()?, '-')?;
    let new = parse_hunk_range(parts.next()?, '+')?;
    if parts.next().is_some() || (old == 0 && new == 0) {
        return None;
    }
    Some((old, new))
}

fn is_allowed_header_meta(line: &str) -> bool {
    line.starts_with("index ")
        || line.starts_with("old mode ")
        || line.starts_with("new mode ")
        || line.starts_with("deleted file mode ")
        || line.starts_with("new file mode ")
        || line.starts_with("similarity index ")
        || line.starts_with("dissimilarity index ")
        || line.starts_with("rename from ")
        || line.starts_with("rename to ")
        || line.starts_with("copy from ")
        || line.starts_with("copy to ")
}

fn patch_matches_path(patch: &str, path: &str) -> bool {
    if patch.is_empty() || patch.contains('\0') {
        return false;
    }
    let mut lines: Vec<&str> = patch.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let Some(first_hunk) = lines.iter().position(|line| line.starts_with("@@ ")) else {
        return false;
    };
    if first_hunk == 0 {
        return false;
    }

    // Validate the single header section before the first hunk.
    let header = &lines[..first_hunk];
    let mut diff_git: Option<&str> = None;
    let mut old_line: Option<&str> = None;
    let mut new_line: Option<&str> = None;
    let mut rename_from: Option<&str> = None;
    let mut rename_to: Option<&str> = None;
    for (at, raw) in header.iter().enumerate() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() || line == "GIT binary patch" || line.starts_with("Binary files ") {
            return false;
        }
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if at != 0 || diff_git.is_some() {
                return false;
            }
            diff_git = Some(rest);
        } else if line.starts_with("--- ") {
            if old_line.is_some() {
                return false;
            }
            old_line = Some(line);
        } else if line.starts_with("+++ ") {
            if new_line.is_some() {
                return false;
            }
            new_line = Some(line);
        } else if let Some(from) = line
            .strip_prefix("rename from ")
            .or_else(|| line.strip_prefix("copy from "))
        {
            if rename_from.is_some() || !valid_repo_relative_path(from) {
                return false;
            }
            rename_from = Some(from);
        } else if let Some(to) = line
            .strip_prefix("rename to ")
            .or_else(|| line.strip_prefix("copy to "))
        {
            if rename_to.is_some() || to != path {
                return false;
            }
            rename_to = Some(to);
        } else if !is_allowed_header_meta(line) {
            return false;
        }
    }

    let (Some(old), Some(new)) = (old_line, new_line) else {
        return false;
    };
    let old_expected = format!("--- a/{path}");
    let new_expected = format!("+++ b/{path}");
    let expected_old_side = if new == "+++ /dev/null" {
        if old != old_expected || rename_from.is_some() || rename_to.is_some() {
            return false;
        }
        path
    } else if new == new_expected {
        if old == old_expected || old == "--- /dev/null" {
            path
        } else if let Some(from) = rename_from
            && rename_to == Some(path)
            && old == format!("--- a/{from}")
        {
            from
        } else {
            return false;
        }
    } else {
        return false;
    };

    if let Some(dg) = diff_git
        && dg != format!("a/{expected_old_side} b/{path}")
    {
        return false;
    }

    // Parse one or more hunks and ensure their exact line counts consume every remaining line.
    let mut idx = first_hunk;
    while idx < lines.len() {
        let Some((old_count, new_count)) = parse_hunk_header(lines[idx].trim_end_matches('\r'))
        else {
            return false;
        };
        idx += 1;
        let mut old_seen = 0usize;
        let mut new_seen = 0usize;
        while old_seen < old_count || new_seen < new_count {
            let Some(&line) = lines.get(idx) else {
                return false;
            };
            if line.starts_with("\\ ") {
                idx += 1;
                continue;
            }
            if line.starts_with(' ') {
                old_seen += 1;
                new_seen += 1;
            } else if line.starts_with('-') {
                old_seen += 1;
            } else if line.starts_with('+') {
                new_seen += 1;
            } else {
                return false;
            }
            if old_seen > old_count || new_seen > new_count {
                return false;
            }
            idx += 1;
        }
        while lines.get(idx).is_some_and(|line| line.starts_with("\\ ")) {
            idx += 1;
        }
    }
    true
}

pub(crate) fn validate_unstage_hunk(path: &str, patch: &str) -> Result<()> {
    if !valid_repo_relative_path(path) {
        return Err(CoreError::Invalid(
            "That path cannot be unstaged here.".into(),
        ));
    }
    if !patch_matches_path(patch, path) {
        return Err(CoreError::Invalid(
            "That patch does not match the named file.".into(),
        ));
    }
    Ok(())
}

/// Unstages one hunk (or single-file patch) from the index without touching the working tree.
pub(crate) async fn unstage_hunk(cwd: &Path, path: &str, patch: &str) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    validate_unstage_hunk(path, patch)?;
    let root = checkout_root(cwd).await?;
    let mut cmd = command(root.as_path());
    cmd.args(SAFE_CONFIG)
        .args(BYTE_EXACT)
        .args([
            "-c",
            "core.quotePath=false",
            "apply",
            "--cached",
            "--reverse",
            "--whitespace=nowarn",
            "-",
        ])
        .stdin(Stdio::piped());
    let mut child = crate::host::process::ManagedChild::spawn(cmd)
        .map_err(|error| CoreError::Git(format!("Could not run git: {error}")))?;
    let mut stdin = child
        .child_mut()
        .stdin
        .take()
        .ok_or_else(|| CoreError::Git("Could not open git stdin".into()))?;
    let payload = if patch.ends_with('\n') {
        patch.to_owned()
    } else {
        format!("{patch}\n")
    };
    let write = async move {
        let result = stdin.write_all(payload.as_bytes()).await;
        drop(stdin);
        result
    };
    let (written, output) = tokio::join!(write, child.output());
    written.map_err(|error| CoreError::Git(format!("Could not write git input: {error}")))?;
    let output = output.map_err(|error| CoreError::Git(format!("Could not run git: {error}")))?;
    if !output.status.success() {
        return Err(CoreError::Git(text(&output.stderr)));
    }
    Ok(())
}
