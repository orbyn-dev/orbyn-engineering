//! File identity and line anchors come from Azure iterations. Hydrate hunks only
//! from the exact Git objects referenced by the selected comparison.
use super::{
    CoreError, MAX_PAGES, PAGE, Path, Result, Target, Value, array, field, invalid, optional, sha,
    too_many,
};
use crate::source_control::{
    forge::{crew::is_commit, parse::first_line},
    git,
};
use orbyn_contracts::{FileDiff, PullFile, PullRevision};
use std::collections::{HashMap, HashSet};

pub(super) fn path_of(path: &str) -> Result<&str> {
    let path = path.strip_prefix('/').unwrap_or(path);
    if path.is_empty()
        || path.contains('\0')
        || path.split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return Err(invalid("file path"));
    }
    Ok(path)
}

pub(super) fn file(change: &Value) -> Result<PullFile> {
    let path = path_of(field(&change["item"], "path"))?;
    let previous_path = change["originalPath"]
        .as_str()
        .or_else(|| change["sourceServerItem"].as_str())
        .map(path_of)
        .transpose()?
        .filter(|old| *old != path)
        .map(str::to_owned);
    let kind = field(change, "changeType").to_lowercase();
    let status = if kind.contains("rename") {
        "renamed"
    } else if kind.contains("delete") {
        "deleted"
    } else if kind.contains("add") {
        "added"
    } else if kind.is_empty() {
        return Err(invalid("change type"));
    } else {
        "modified"
    };
    Ok(PullFile {
        path: path.into(),
        previous_path,
        status: status.into(),
        additions: 0,
        deletions: 0,
        patch: None,
        viewed: false,
        viewed_synced: false,
    })
}

fn files(entries: &[Value], local: Option<Vec<FileDiff>>) -> Result<Vec<PullFile>> {
    let mut by_path = local
        .unwrap_or_default()
        .into_iter()
        .map(|d| (d.path.clone(), d))
        .collect::<HashMap<_, _>>();
    let mut result = Vec::new();
    for entry in entries {
        if entry["item"]["isFolder"] == true || field(&entry["item"], "gitObjectType") == "tree" {
            continue;
        }
        let mut row = file(entry)?;
        if let Some(diff) = by_path.remove(&row.path) {
            row.additions = diff.additions.into();
            row.deletions = diff.deletions.into();
            row.patch = Some(diff.patch).filter(|p| !p.is_empty());
        }
        result.push(row);
    }
    Ok(result)
}

pub(super) struct Iteration {
    pub id: u64,
    pub base: Option<String>,
    pub head: String,
}

impl Target {
    pub(super) async fn latest(&self, cwd: &Path, number: u64) -> Result<Iteration> {
        let row = self
            .get(
                cwd,
                "pullRequestIterations",
                &[format!("pullRequestId={number}")],
                &[],
            )
            .await?;
        let iteration = array(&row, "value")?
            .iter()
            .max_by_key(|r| r["id"].as_u64())
            .ok_or_else(|| invalid("iteration"))?;
        Ok(Iteration {
            id: iteration["id"]
                .as_u64()
                .filter(|id| *id > 0)
                .ok_or_else(|| invalid("iteration ID"))?,
            base: sha(&iteration["commonRefCommit"]),
            head: sha(&iteration["sourceRefCommit"]).ok_or_else(|| invalid("iteration head"))?,
        })
    }

    pub(super) async fn changes(
        &self,
        cwd: &Path,
        number: u64,
        iteration: u64,
    ) -> Result<Vec<Value>> {
        let route = [
            format!("pullRequestId={number}"),
            format!("iterationId={iteration}"),
        ];
        let mut result = Vec::new();
        let mut skip = 0;
        for _ in 0..MAX_PAGES {
            let page = self
                .get(
                    cwd,
                    "pullRequestIterationChanges",
                    &route,
                    &[
                        format!("$skip={skip}"),
                        format!("$top={PAGE}"),
                        "$compareTo=0".into(),
                    ],
                )
                .await?;
            let rows = array(&page, "changeEntries")?;
            if rows.len() > PAGE {
                return Err(too_many());
            }
            result.extend_from_slice(rows);
            match page["nextSkip"].as_u64() {
                None | Some(0) if page["nextTop"].as_u64().unwrap_or(0) == 0 => return Ok(result),
                Some(next) if next > skip && !rows.is_empty() => skip = next,
                _ => return Err(invalid("change page cursor")),
            }
        }
        Err(too_many())
    }
}

pub(in crate::source_control::forge) async fn pull_files(
    cwd: &Path,
    number: u64,
) -> Result<Vec<PullFile>> {
    let target = Target::resolve(cwd).await?;
    let iteration = target.latest(cwd, number).await?;
    let entries = target.changes(cwd, number, iteration.id).await?;
    let local = if let Some(base) = iteration.base {
        git::diff_between(cwd, &base, &iteration.head).await.ok()
    } else {
        None
    };
    files(&entries, local)
}

pub(in crate::source_control::forge) async fn revision_files(
    cwd: &Path,
    sha: &str,
) -> Result<Vec<PullFile>> {
    if !is_commit(sha) {
        return Err(CoreError::Invalid("Choose a full commit ID.".into()));
    }
    let target = Target::resolve(cwd).await?;
    let mut entries = Vec::new();
    for _ in 0..MAX_PAGES {
        let page = target
            .get(
                cwd,
                "changes",
                &[format!("commitId={sha}")],
                &[format!("skip={}", entries.len()), format!("top={PAGE}")],
            )
            .await?;
        let rows = array(&page, "changes")?;
        if rows.len() > PAGE {
            return Err(too_many());
        }
        entries.extend_from_slice(rows);
        if rows.len() < PAGE {
            return files(&entries, git::commit_diff(cwd, sha).await.ok());
        }
    }
    Err(too_many())
}

pub(in crate::source_control::forge) async fn pull_revisions(
    cwd: &Path,
    number: u64,
) -> Result<Vec<PullRevision>> {
    let target = Target::resolve(cwd).await?;
    let route = [format!("pullRequestId={number}")];
    let mut query = vec![format!("$top={PAGE}")];
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for _ in 0..MAX_PAGES {
        let page = target
            .get(cwd, "pullRequestCommits", &route, &query)
            .await?;
        let rows = array(&page, "value")?;
        if rows.len() > PAGE {
            return Err(too_many());
        }
        for row in rows {
            let sha = sha(row).ok_or_else(|| invalid("commit"))?;
            if !seen.insert(sha.clone()) {
                return Err(invalid("repeated commit page"));
            }
            result.push(PullRevision {
                sha,
                message: first_line(field(row, "comment")),
                author: optional(&row["author"], "name"),
                committed_at: optional(&row["committer"], "date")
                    .or_else(|| optional(&row["author"], "date")),
            });
        }
        let Some(token) = optional(&page, "continuation_token") else {
            result.reverse();
            return Ok(result);
        };
        if token.len() > 1024 || token.chars().any(char::is_control) || rows.is_empty() {
            return Err(invalid("commit page cursor"));
        }
        query.truncate(1);
        query.push(format!("continuationToken={token}"));
    }
    Err(too_many())
}
