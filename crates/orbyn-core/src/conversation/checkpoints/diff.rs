use std::path::Path;

use orbyn_contracts::{CommitInfo, FileDiff, RunChanges, ThreadTurnTotals};
use serde_json::Value;

use super::claude_write_paths;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git;

const MAX_CHANGED_PATHS: usize = 200;

/// Paths a raw engine item says were written: Codex's `fileChange` and Claude's own
/// file tools.
pub(super) fn reported_paths(kind: &str, raw: &Value) -> Vec<String> {
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
    match kind {
        "fileChange" => raw
            .get("changes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|change| text(change.get("path")))
            .collect(),
        "tool_use" => claude_write_paths(raw),
        _ => Vec::new(),
    }
}

impl Core {
    /// The lines and files each completed turn changed, summed over the thread's trusted repositories.
    /// A turn with no readable repository is left out; repositories that could not be counted go in `skipped`.
    pub async fn thread_turn_totals(&self, thread_id: &str) -> Result<Vec<ThreadTurnTotals>> {
        let thread = self.store.thread(thread_id)?;
        if !self.store.project(&thread.project_id)?.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let worktrees = crate::repos::trusted_worktrees(&self.store, &thread)?;
        let repo_count = if worktrees.is_empty() {
            1
        } else {
            self.store.thread_repos(thread_id)?.len()
        };
        let mut totals = Vec::new();
        for checkpoint in self.store.checkpoints(thread_id)? {
            let Some(end) = checkpoint.end else {
                continue;
            };
            let mut row = ThreadTurnTotals {
                run_id: checkpoint.run_id.clone(),
                added: 0,
                removed: 0,
                files: 0,
                skipped: 0,
            };
            let mut counted = 0usize;
            if worktrees.is_empty() {
                if let Ok((added, removed, files)) =
                    git::diff_between_totals(Path::new(&thread.cwd), &checkpoint.start, &end).await
                {
                    row.added = added;
                    row.removed = removed;
                    row.files = files;
                    counted = 1;
                }
            } else {
                for (repo_id, worktree) in &worktrees {
                    let Some(ends) =
                        self.store
                            .repository_checkpoint(thread_id, &checkpoint.run_id, repo_id)?
                    else {
                        continue;
                    };
                    let Some(end) = ends.end else {
                        continue;
                    };
                    let Ok((added, removed, files)) =
                        git::diff_between_totals(worktree, &ends.start, &end).await
                    else {
                        continue;
                    };
                    row.added = row.added.saturating_add(added);
                    row.removed = row.removed.saturating_add(removed);
                    row.files = row.files.saturating_add(files);
                    counted += 1;
                }
            }
            if counted == 0 {
                continue;
            }
            row.skipped = u32::try_from(repo_count - counted).unwrap_or(u32::MAX);
            totals.push(row);
        }
        Ok(totals)
    }

    pub async fn turn_diff(&self, thread_id: &str, run_id: &str) -> Result<Vec<FileDiff>> {
        let thread = self.trusted_thread(thread_id)?;
        let repo = self.checkpoint_repo(&thread)?;
        let checkpoint = self.thread_checkpoint(thread_id, run_id, repo.as_deref())?;
        let end = checkpoint
            .end
            .ok_or_else(|| CoreError::Invalid("This turn is still running.".into()))?;
        git::diff_between(Path::new(&thread.cwd), &checkpoint.start, &end).await
    }

    /// Everything the thread has changed, up to the files as they are now.
    pub async fn full_thread_diff(&self, thread_id: &str) -> Result<Vec<FileDiff>> {
        let thread = self.trusted_thread(thread_id)?;
        let repo = self.checkpoint_repo(&thread)?;
        let first = match repo.as_deref() {
            Some(repo_id) => self
                .store
                .first_repository_checkpoint(thread_id, repo_id)?
                .map(|ends| ends.start),
            None => self
                .store
                .checkpoints(thread_id)?
                .into_iter()
                .next()
                .map(|checkpoint| checkpoint.start),
        };
        let Some(start) = first else {
            return Ok(Vec::new());
        };
        let cwd = Path::new(&thread.cwd);
        let now = git::snapshot(cwd, None, &self.scratch_index()?).await?;
        git::diff_between(cwd, &start, &now).await
    }

    pub async fn branch_diff(&self, thread_id: &str, base: &str) -> Result<Vec<FileDiff>> {
        let thread = self.trusted_thread(thread_id)?;
        git::branch_diff(Path::new(&thread.cwd), base).await
    }

    pub async fn commit_diff(&self, thread_id: &str, sha: &str) -> Result<Vec<FileDiff>> {
        let thread = self.trusted_thread(thread_id)?;
        git::commit_diff(Path::new(&thread.cwd), sha).await
    }

    pub async fn thread_commits(&self, thread_id: &str) -> Result<Vec<CommitInfo>> {
        let thread = self.trusted_thread(thread_id)?;
        git::recent_commits(Path::new(&thread.cwd), 100).await
    }

    /// The files this run's engine reported writing, from its stored items.
    pub fn run_changes(&self, id: &str, run_id: &str) -> Result<RunChanges> {
        let run = self.store.run(run_id)?;
        if run.thread_id != id {
            return Err(CoreError::NotFound("run".into()));
        }
        let items = self.store.run_items(id, run_id)?;
        let mut paths: Vec<String> = Vec::new();
        for item in &items {
            for path in reported_paths(&item.kind, &item.raw) {
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
        }
        let files = self.store.changed_files(run_id)?;
        // A declared file reached the list through the handshake, not an item.
        let checkout = std::path::Path::new(&self.store.thread(id)?.cwd).to_path_buf();
        for file in &files {
            let absolute = checkout.join(&file.path).to_string_lossy().into_owned();
            if !paths.contains(&file.path) && !paths.contains(&absolute) {
                paths.push(file.path.clone());
            }
        }
        let truncated = paths.len() > MAX_CHANGED_PATHS;
        paths.truncate(MAX_CHANGED_PATHS);
        Ok(RunChanges {
            run_id: run_id.to_owned(),
            paths,
            truncated,
            files,
        })
    }
}
