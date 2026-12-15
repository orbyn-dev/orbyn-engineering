use std::time::Instant;

use orbyn_contracts::{CheckOutcome, CrewPathPattern, NamedParams};

use super::command::{run_line, tail};
use super::{Ran, Site, error, ran};
use crate::error::CoreError;

/// The most a diff-size count reads of an untracked file.
const COUNTED_BYTES: u64 = 2 * 1024 * 1024;
/// The most a secret scan reads of one changed file: a larger one fails as an error, never as a

/// Whether `path` is inside the pattern: the same file, or under a `dir/**` tree.
pub fn covers(pattern: &CrewPathPattern, path: &str) -> bool {
    CrewPathPattern::new(path).is_ok_and(|file| pattern.overlaps(&file))
}

/// Every path that differs from the starting commit: changed tracked files and new ones.
pub(in crate::crew) async fn changed(site: &Site<'_>) -> Result<Vec<String>, CoreError> {
    use crate::source_control::git::git_byte_exact as git;
    // GIT_ATTR_SOURCE keeps the checkout's own .gitattributes out of the read. Git before 2.40 ignores it, and there
    // a text attribute could normalize a byte change away, so an old Git is an error, never a pass.
    if !crate::source_control::git::reads_attributes_from_source(site.worktree).await {
        return Err(CoreError::Git(
            "The checkout needs Git 2.40 or later: older Git could let its own attributes hide a byte change from this check."
                .into(),
        ));
    }
    // GIT_ATTR_SOURCE does not replace info/attributes. Do not read its contents:
    // encoding and eol attributes there could normalize a byte change away.
    let location = git(
        site.worktree,
        &["rev-parse", "--git-path", "info/attributes"],
    )
    .await?;
    let location = std::str::from_utf8(&location)
        .map_err(|_| CoreError::Git("The Git attributes path is not valid UTF-8.".into()))?;
    let location = location.strip_suffix('\n').unwrap_or(location);
    let location = location.strip_suffix('\r').unwrap_or(location);
    let attributes = site.worktree.join(location);
    match std::fs::symlink_metadata(&attributes) {
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => {}
        Ok(meta) if meta.is_file() && meta.len() == 0 => {
            std::fs::File::open(&attributes).map_err(|_| CoreError::Git("Git info/attributes cannot be inspected.".into()))?;
        }
        _ => return Err(CoreError::Git("Git info/attributes overrides must be absent or an empty readable regular file for Crew checks.".into())),
    }
    // A flagged entry can hide a tracked edit, including when the flag predates this task. A Git that
    // cannot list the index is its own refusal, never "no flags": the two are different failures and
    // the sentence a person reads has to say which one happened.
    match crate::crew::index_flags::flagged(site.worktree).await {
        Ok(flags) if flags.is_empty() => {}
        Ok(_) => {
            return Err(CoreError::Git(
                "The checkout has index flags that hide changes.".into(),
            ));
        }
        Err(error) => {
            return Err(CoreError::Git(format!(
                "The checkout's git index could not be read ({}).",
                error.public_message()
            )));
        }
    }
    let base = site.base.unwrap_or("HEAD");
    let tracked = git(
        site.worktree,
        &[
            "diff",
            "--no-renames",
            "--no-ext-diff",
            "--name-only",
            "-z",
            base,
        ],
    )
    .await?;
    let fresh = git(
        site.worktree,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )
    .await?;
    let mut paths: Vec<String> = tracked
        .split(|b| *b == 0)
        .chain(fresh.split(|b| *b == 0))
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect();
    paths.sort();
    paths.dedup();
    Ok(paths)
}

pub(super) async fn file_scope(
    only: &[CrewPathPattern],
    site: &Site<'_>,
    description: String,
    started: Instant,
) -> Ran {
    let files = match changed(site).await {
        Ok(files) => files,
        Err(why) => return error(description, &why.public_message(), started),
    };
    let outside: Vec<&String> = files
        .iter()
        .filter(|file| !only.iter().any(|p| covers(p, file)))
        .collect();
    let log = format!("{} changed, {} outside\n", files.len(), outside.len());
    let mut result = ran(
        if outside.is_empty() {
            CheckOutcome::Pass
        } else {
            CheckOutcome::Fail
        },
        description,
        log,
        started,
    );
    if !outside.is_empty() {
        result.names = outside.iter().map(|f| (*f).clone()).collect();
        let shown: Vec<&str> = outside.iter().take(10).map(|f| f.as_str()).collect();
        let more = outside.len().saturating_sub(shown.len());
        result.reason = Some(format!(
            "Files changed outside the paths you were given: {}{}.",
            shown.join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        ));
    }
    result
}

pub(super) async fn diff_size(
    max_files: Option<u64>,
    max_lines: Option<u64>,
    site: &Site<'_>,
    description: String,
    started: Instant,
) -> Ran {
    let counted = async {
        let files = changed(site).await?;
        let base = site.base.unwrap_or("HEAD");
        let numstat = crate::source_control::git::git_byte_exact(
            site.worktree,
            &[
                "diff",
                "--no-renames",
                "--no-ext-diff",
                "--numstat",
                "-z",
                base,
            ],
        )
        .await?;
        let text = String::from_utf8_lossy(&numstat).into_owned();
        let mut lines: u64 = text
            .split('\0')
            .filter_map(|row| {
                let mut cells = row.split('\t');
                let added = cells.next()?.trim().parse::<u64>().ok()?;
                let removed = cells.next()?.trim().parse::<u64>().ok()?;
                Some(added + removed)
            })
            .sum();
        let fresh = crate::source_control::git::git_byte_exact(
            site.worktree,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )
        .await?;
        for name in fresh.split(|b| *b == 0).filter(|n| !n.is_empty()) {
            let path = site.worktree.join(String::from_utf8_lossy(name).as_ref());
            if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= COUNTED_BYTES)
                && let Ok(bytes) = std::fs::read(&path)
            {
                lines += bytes.iter().filter(|b| **b == b'\n').count() as u64;
            }
        }
        Ok::<_, CoreError>((files.len() as u64, lines))
    };
    let (files, lines) = match counted.await {
        Ok(counts) => counts,
        Err(why) => return error(description, &why.public_message(), started),
    };
    let too_many = max_files.is_some_and(|max| files > max);
    let too_long = max_lines.is_some_and(|max| lines > max);
    let mut result = ran(
        if too_many || too_long {
            CheckOutcome::Fail
        } else {
            CheckOutcome::Pass
        },
        description,
        format!("{files} files, {lines} lines\n"),
        started,
    );
    if too_many || too_long {
        result.reason = Some(format!(
            "The change is larger than allowed: {files} files and {lines} lines."
        ));
    }
    result
}

/// Runs a `repo_required` check: the repository's own checks from `.orbyn/crew.json`, in order,
/// as the merge queue reads them. The file is read at the commit the task started from, so a
/// worker's edit to that file cannot lower the bar (the commands themselves still run in the checkout the worker left, so
/// files they call are guarded only by the key's `protected_paths`). Every check must exit 0; the check passes
/// when the repository declares none.
pub(super) async fn repo_required(
    params: &NamedParams,
    site: &Site<'_>,
    description: String,
    started: Instant,
) -> Ran {
    if Instant::now() >= site.deadline {
        return error(
            description,
            "The task's time budget ran out before this check could run.",
            started,
        );
    }
    // No starting commit is an error: the checkout's own HEAD is a commit the worker controls, so reading the file there would
    // let a worker lower the bar by committing a `crew.json` with no checks.
    let Some(commit) = site.base.map(str::to_owned) else {
        return error(
            description,
            "The task's starting commit is not recorded, so the repository's own checks cannot be read at it.",
            started,
        );
    };
    let checks = match crate::crew::autopilot::merge::repo_checks(site.worktree, &commit).await {
        Ok(checks) => checks,
        Err(why) => return error(description, &why.public_message(), started),
    };
    let label = params
        .name
        .as_ref()
        .map(|name| format!(" ({})", name.as_str()))
        .or_else(|| {
            params
                .note
                .as_ref()
                .map(|note| format!(" ({})", note.as_str()))
        })
        .unwrap_or_default();
    if checks.is_empty() {
        return ran(
            CheckOutcome::Pass,
            description,
            format!(".orbyn/crew.json{label} declares no checks\n"),
            started,
        );
    }
    let mut log = format!("{} repository check(s){label} at {commit}\n", checks.len());
    let mut failed: Vec<String> = Vec::new();
    let mut errored: Vec<String> = Vec::new();
    for line in &checks {
        if Instant::now() >= site.deadline {
            return error(
                description,
                "The task's time budget ran out while the repository's own checks ran.",
                started,
            );
        }
        // run_line holds a whole command run; boxed to keep it off this check chain's stack.
        let one = Box::pin(run_line(line, site.worktree, site.deadline)).await;
        match one.outcome {
            CheckOutcome::Pass => log.push_str(&format!("pass: {line}\n")),
            CheckOutcome::Fail => {
                log.push_str(&format!("fail: {line}\n{}\n", tail(&one.log, 800)));
                failed.push(line.clone());
            }
            _ => {
                log.push_str(&format!(
                    "error: {line}: {}\n",
                    one.reason.unwrap_or_default()
                ));
                errored.push(line.clone());
            }
        }
    }
    if failed.is_empty() && errored.is_empty() {
        return ran(CheckOutcome::Pass, description, log, started);
    }
    let outcome = if errored.is_empty() {
        CheckOutcome::Fail
    } else {
        CheckOutcome::Error
    };
    let mut result = ran(outcome, description, log, started);
    let listed: Vec<String> = failed
        .iter()
        .chain(errored.iter())
        .take(5)
        .map(|line| format!("`{line}`"))
        .collect();
    result.reason = Some(format!(
        "The repository's own checks did not pass: {}.",
        listed.join(", ")
    ));
    result.names = failed;
    result.names.extend(errored);
    result
}
