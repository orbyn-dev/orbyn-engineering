//! Recreate only the linked checkout already recorded on a person's thread.

use std::path::{Path, PathBuf};

use orbyn_contracts::{PolicyEffect, ThreadRestorePreview};
use serde_json::json;

use super::{Core, CoreError, Result, plain, status};
use crate::host::terminal::TerminalManager;
use crate::source_control::git::{
    RegisteredWorktree, preview_missing_worktree, restore_missing_worktree,
};
use crate::store::{AuditRecord, Store};

fn stale() -> CoreError {
    CoreError::Stale("The checkout changed. Preview it again before restoring.".into())
}

fn binding(store: &Store, id: &str, revision: String) -> Result<(PathBuf, ThreadRestorePreview)> {
    let thread = store.thread(id)?;
    crate::conversation::runs::check_person_thread(&thread)?;
    let project = store.project(&thread.project_id)?;
    if !project.trusted {
        return Err(CoreError::FolderUntrustedFiles);
    }
    let tree = thread
        .worktree
        .filter(|tree| project.is_git && tree.path == thread.cwd && !tree.branch.is_empty())
        .ok_or_else(|| CoreError::Invalid("This thread has no managed Git checkout.".into()))?;
    Ok((
        project.path.into(),
        ThreadRestorePreview {
            thread_id: thread.id,
            project_id: project.id,
            path: tree.path,
            branch: tree.branch,
            revision,
            warning: "Only committed files at this revision can be restored. Uncommitted work cannot be recovered. Setup will not run.".into(),
        },
    ))
}

fn check_idle(store: &Store, terminals: &TerminalManager, root: &Path) -> Result<()> {
    for archived in [false, true] {
        for thread in store.list_threads(None, archived)? {
            if plain(Path::new(&thread.cwd)).starts_with(root)
                && (thread.active_run.is_some()
                    || crate::agents::console::console_alive(terminals, &thread.id)
                    || !store.list_queue(&thread.id)?.is_empty())
            {
                return Err(CoreError::RunsActive);
            }
        }
    }
    Ok(())
}

impl Core {
    pub async fn preview_thread_restore(&self, id: &str) -> Result<ThreadRestorePreview> {
        let (repo, mut preview) = binding(&self.store, id, String::new())?;
        let path = Path::new(&preview.path);
        check_idle(&self.store, &self.terminals, path)?;
        preview.revision = status::bounded(
            status::DEADLINE,
            preview_missing_worktree(&repo, path, &preview.branch),
        )
        .await?
        .revision;
        Ok(preview)
    }

    pub async fn restore_thread_checkout(
        &self,
        id: &str,
        confirmed: &ThreadRestorePreview,
        actor: &str,
    ) -> Result<ThreadRestorePreview> {
        let permit = self.explorer.writer.clone().lock_owned().await;
        let preview = self.preview_thread_restore(id).await?;
        if preview != *confirmed {
            return Err(stale());
        }
        let (store, workspace) = (self.store.clone(), self.workspace.clone());
        let (explorer, terminals) = (self.explorer.clone(), self.terminals.clone());
        let audit = AuditRecord {
            actor: actor.into(),
            action: "thread.worktree.restore".into(),
            target: preview.project_id.clone(),
            decision: None,
            source: "user".into(),
            thread_id: Some(id.into()),
            run_id: None,
            detail: json!({"revision": preview.revision}),
        };
        store.append_audit(&audit)?;
        // Keep the writer and the checkout fence until Git finishes even if
        // the person closes the window while the request is in progress.
        tokio::spawn(async move {
            let _permit = permit;
            let expected = RegisteredWorktree {
                path: preview.path.clone().into(),
                branch: Some(preview.branch.clone()),
                revision: preview.revision.clone(),
            };
            let _fence = workspace.fence_removal(&expected.path);
            let result = async {
                let recheck = || {
                    let (repo, current) =
                        binding(&store, &preview.thread_id, preview.revision.clone())?;
                    if current != preview {
                        return Err(stale());
                    }
                    check_idle(&store, &terminals, &expected.path)?;
                    Ok(repo)
                };
                let repo = recheck()?;
                // Never cancel a checkout midway through writing its files.
                // SCM reports how to inspect and set aside a partial folder.
                let restored = restore_missing_worktree(&repo, &expected).await?;
                if restored != expected || recheck()? != repo {
                    return Err(stale());
                }
                Ok(())
            }
            .await;
            explorer.changed(&preview.project_id);
            let (action, decision) = if result.is_ok() {
                ("thread.worktree.restored", PolicyEffect::Allow)
            } else {
                ("thread.worktree.restore_failed", PolicyEffect::Deny)
            };
            store.append_audit(&AuditRecord {
                action: action.into(),
                decision: Some(decision),
                ..audit
            })?;
            result.map(|()| preview)
        })
        .await
        .map_err(|_| CoreError::Internal("Checkout restoration ended unexpectedly.".into()))?
    }
}
