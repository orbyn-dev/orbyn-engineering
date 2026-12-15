//! Diffs over checkpoints, and moving a thread back: restoring files, rewinding
//! the conversation, forking it and switching engines. An engine session cannot
//! follow a fork or a switch, so each leaves a budgeted handoff for the next run; a
//! rewind keeps the session when the engine can roll it back natively.

use std::path::{Path, PathBuf};

use orbyn_contracts::Thread;
use serde_json::Value;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::AuditRecord;
use crate::util::new_id;

mod diff;
mod restore;
mod rewind;

#[cfg(test)]
mod tests;

/// The ref one folder's checkpoint is kept under. Two repositories of one thread can share a Git common directory:
/// two linked worktrees of one repository are enrolled as two repositories, and one ref would be written twice, so
/// the folder's repository is part of the name and no recorded checkpoint is left unreachable
/// (docs/architecture.md).
pub fn checkpoint_ref(thread_id: &str, run_id: &str, repo_id: Option<&str>, point: &str) -> String {
    let folder = repo_id.map_or_else(
        || "checkout".to_owned(),
        |repo_id| format!("repo-{repo_id}"),
    );
    format!("refs/orbyn/checkpoints/{thread_id}/{run_id}/{folder}/{point}")
}

/// The file a Claude tool block says it writes.
pub(crate) fn claude_write_paths(block: &Value) -> Vec<String> {
    let pointer = match block.get("name").and_then(Value::as_str) {
        Some("Write" | "Edit" | "MultiEdit") => "/input/file_path",
        Some("NotebookEdit") => "/input/notebook_path",
        _ => return Vec::new(),
    };
    block
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .into_iter()
        .collect()
}

/// A refusal with the status and code a client already knows, and plain words for a person.
pub(super) fn refused(status: u16, code: &'static str, message: &str) -> CoreError {
    CoreError::Refused {
        status,
        code,
        message: message.to_owned(),
        detail: Value::Null,
    }
}

impl Core {
    /// The thread a checkpoint read diffs the checkout of: the repository asked for, else the primary, with
    /// its worktree as the folder. A multi-repository task folder is never handed to Git.
    pub(super) fn trusted_thread(&self, id: &str) -> Result<Thread> {
        let thread = self.scoped_thread(id)?;
        if !self.store.project(&thread.project_id)?.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        Ok(thread)
    }

    /// The thread a write to its own files acts in. A multi-repository thread's engine works in the task folder,
    /// so a file restore stays relative to it; only the reads above resolve one repository.
    pub(crate) fn idle_thread(&self, id: &str) -> Result<Thread> {
        let thread = self.store.thread(id)?;
        if !self.store.project(&thread.project_id)?.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        if thread.active_run.is_some() {
            return Err(CoreError::ThreadBusy);
        }
        Ok(thread)
    }

    pub(super) fn scratch_index(&self) -> Result<std::path::PathBuf> {
        let dir = self.config.data_dir.join("runs");
        std::fs::create_dir_all(&dir)?;
        Ok(dir.join(format!("index-{}", new_id())))
    }

    /// The folders a restore moves, each with its repository: every trusted repository's worktree of a
    /// multi-repository thread, or the engine's own folder for an ordinary one. A task folder is never one, so a
    /// restore used to fail there; an ordinary thread's restore stays in its own folder as it always did.
    pub(super) fn restore_roots(&self, thread: &Thread) -> Result<Vec<(Option<String>, PathBuf)>> {
        let worktrees = crate::repos::trusted_worktrees(&self.store, thread)?;
        Ok(if worktrees.is_empty() {
            vec![(None, PathBuf::from(&thread.cwd))]
        } else {
            worktrees
                .into_iter()
                .map(|(repo_id, worktree)| (Some(repo_id), worktree))
                .collect()
        })
    }

    /// Refuses a restore while another live thread shares a folder it would move, since that thread's work would
    /// be overwritten without its knowledge. Every restore root is checked, and so is the thread's own folder: a
    /// multi-repository thread's folder is a task folder another thread can be working in, and only the roots are
    /// ever written (docs/multi-repo.md).
    pub(super) fn refuse_shared_roots(
        &self,
        thread: &Thread,
        roots: &[(Option<String>, PathBuf)],
    ) -> Result<()> {
        let own = PathBuf::from(&thread.cwd);
        for path in std::iter::once(&own).chain(roots.iter().map(|(_, worktree)| worktree)) {
            let shared = self.store.threads_sharing_path(path, &thread.id)?;
            if !shared.is_empty() {
                return Err(CoreError::SharedDirectory(shared.len()));
            }
        }
        Ok(())
    }

    /// The repository a checkpoint read of this thread is in: the one its stored `cwd` names, because a read
    /// resolves the thread to a worktree and a task folder is not a checkout. `None` for an ordinary thread, whose
    /// checkpoint is its own folder (docs/multi-repo.md).
    pub(super) fn checkpoint_repo(&self, thread: &Thread) -> Result<Option<String>> {
        let repos = self.store.thread_repos(&thread.id)?;
        let cwd = Path::new(&thread.cwd);
        Ok(repos
            .iter()
            .find(|repo| Path::new(&repo.worktree_path) == cwd)
            .or_else(|| repos.first())
            .map(|repo| repo.repo_id.clone()))
    }

    pub(super) fn thread_checkpoint(
        &self,
        thread_id: &str,
        run_id: &str,
        repo: Option<&str>,
    ) -> Result<orbyn_contracts::Checkpoint> {
        let found = match repo {
            // A repository's ends are commits in its own Git objects, so its row is the one to read.
            Some(repo_id) => self
                .store
                .repository_checkpoint(thread_id, run_id, repo_id)?
                .map(|ends| orbyn_contracts::Checkpoint {
                    run_id: run_id.to_owned(),
                    start: ends.start,
                    end: ends.end,
                    created_at: ends.created_at,
                }),
            None => self
                .store
                .checkpoints(thread_id)?
                .into_iter()
                .find(|checkpoint| checkpoint.run_id == run_id),
        };
        found.ok_or_else(|| CoreError::NotFound("checkpoint".into()))
    }

    pub(super) fn audit_record(
        &self,
        actor: &str,
        action: &str,
        thread_id: &str,
        detail: serde_json::Value,
    ) -> AuditRecord {
        AuditRecord {
            actor: actor.to_owned(),
            action: action.to_owned(),
            target: thread_id.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: Some(thread_id.to_owned()),
            run_id: None,
            detail,
        }
    }

    pub(super) fn audit_thread(
        &self,
        actor: &str,
        action: &str,
        thread_id: &str,
        detail: serde_json::Value,
    ) -> Result<()> {
        self.store
            .append_audit(&self.audit_record(actor, action, thread_id, detail))?;
        Ok(())
    }
}
