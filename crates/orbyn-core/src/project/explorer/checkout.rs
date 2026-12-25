//! A short-lived Code request. Never selects or creates a conversation.
mod files;
mod managed;
mod terminal;

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{ExplorerFileAction, FileDiff, SetCheckoutStage};
use serde_json::json;

use super::{Core, CoreError, Guard, Result, Target, sha256_hex, write};
use crate::source_control::git;
use crate::store::AuditRecord;

/// An opaque path id alone survives a directory replacement. Fence Code requests with
/// the directory's filesystem identity as well, without invalidating it on edits.
pub(super) fn revision(path: &Path) -> Result<String> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_dir() || crate::util::canonicalize(path)? != path {
        return Err(missing());
    }
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}:{:?}", meta.dev(), meta.ino(), meta.created().ok())
    };
    #[cfg(not(unix))]
    let identity = format!("{:?}", meta.created().ok());
    Ok(sha256_hex(
        format!("{}:{identity}", path.display()).as_bytes(),
    ))
}

/// A managed thread works from the parent of its registered checkouts.
pub(super) fn listed_owner(core: &Core, target: &Target) -> Option<String> {
    managed::owner(core, target, crate::repos::asked_repo().as_deref())
        .ok()
        .flatten()
}

fn missing() -> CoreError {
    CoreError::NotFound("checkout".into())
}

pub struct CodeCheckout {
    core: Arc<Core>,
    target: Target,
    guard: Guard,
    repo: Option<String>,
    revision: String,
    managed_owner: Option<String>,
}

impl Core {
    pub async fn code_checkout(
        self: &Arc<Self>,
        project: &str,
        worktree: &str,
        repo: Option<String>,
        expected: &str,
    ) -> Result<CodeCheckout> {
        let target = crate::in_repo(repo.clone(), self.fresh_target(project, worktree)).await?;
        let guard = self.explorer_guard(&target)?;
        let managed_owner = managed::owner(self, &target, repo.as_deref())?;
        let guard = match &managed_owner {
            Some(id) => Guard::with_library_for_thread(
                &target.path,
                &self.config.data_dir,
                id,
                self.workspace.root().ok(),
            )?,
            None => guard,
        };
        guard.resolve("")?;
        let checkout = CodeCheckout {
            core: self.clone(),
            target,
            guard,
            repo,
            revision: expected.to_owned(),
            managed_owner,
        };
        checkout.check()?;
        Ok(checkout)
    }
}

impl CodeCheckout {
    fn check(&self) -> Result<()> {
        let project = self.core.store.project(&self.target.project.id)?;
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let path = if let Some(repo) = &self.repo
            && repo != &project.id
        {
            let row = self
                .core
                .store
                .repo(&project.id, repo)?
                .ok_or_else(missing)?;
            if !row.trusted {
                return Err(CoreError::FolderUntrusted);
            }
            row.path
        } else {
            project.path
        };
        if path != self.target.project.path
            || self.guard.root() != self.target.path
            || managed::owner(&self.core, &self.target, self.repo.as_deref())? != self.managed_owner
            || crate::util::canonicalize(Path::new(&path)).ok().as_deref() != Some(Path::new(&path))
            || revision(&self.target.path)? != self.revision
        {
            return Err(missing());
        }
        Ok(())
    }

    pub async fn tree(
        self,
        path: &str,
        filter: &str,
        refresh: bool,
    ) -> Result<orbyn_contracts::ExplorerTree> {
        let level = self
            .core
            .list_tree(&self.target, self.guard.clone(), path, filter, refresh)
            .await?;
        self.check()?;
        Ok(level)
    }

    fn writable(&self) -> Result<()> {
        self.check()?;
        if self.target.reason().is_some() || self.guard.root().metadata()?.permissions().readonly()
        {
            return Err(CoreError::PolicyDenied(
                "This checkout is read-only.".into(),
            ));
        }
        write::refuse_active_sessions(
            &self.core.store,
            &self.core.terminals,
            &self.target.project.id,
            std::slice::from_ref(&self.target.path),
            self.managed_owner.as_deref(),
        )
    }

    /// Serialize with Explorer actions and refresh membership AFTER waiting. The permit
    /// stays with the effect even if its HTTP request is cancelled.
    async fn effect<T: Send + 'static>(
        self,
        actor: &str,
        action: &'static str,
        apply: impl FnOnce(&Self) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let permit = self.core.explorer.writer.clone().lock_owned().await;
        let checkout = self
            .core
            .code_checkout(
                &self.target.project.id,
                &self.target.id,
                self.repo.clone(),
                &self.revision,
            )
            .await?;
        let audit = AuditRecord {
            actor: actor.to_owned(),
            action: action.into(),
            target: self.target.project.id.clone(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: json!({"worktree_id":self.target.id,"repo_id":self.repo}),
        };
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let core = &checkout.core;
            core.store.append_audit(&audit)?;
            let result = core.workspace.admit_with(|| {
                checkout.writable()?;
                apply(&checkout)
            });
            if result.is_ok() {
                core.explorer.changed(&checkout.target.project.id);
            }
            result
        })
        .await
        .map_err(|_| CoreError::Internal("The checkout operation stopped.".into()))?
    }

    pub async fn file_action(self, action: ExplorerFileAction, actor: &str) -> Result<()> {
        self.effect(actor, "code.file_action", move |checkout| {
            write::apply(&checkout.guard, &action)
        })
        .await
    }

    fn git_root(&self) -> Result<&Path> {
        if !self.target.project.is_git || self.target.subfolder {
            return Err(CoreError::Invalid(
                "Open a Git checkout to use source control.".into(),
            ));
        }
        Ok(self.guard.root())
    }

    pub async fn diff(&self, staged: bool) -> Result<Vec<FileDiff>> {
        let root = self.git_root()?;
        let mut changes = super::status::bounded(
            super::status::DEADLINE,
            git::checkout_changes(root, staged, |path| self.guard.resolve(path).is_ok()),
        )
        .await?;
        self.check()?;
        for file in &mut changes {
            file.repo_id.clone_from(&self.repo);
        }
        Ok(changes)
    }

    pub async fn stage(self, request: SetCheckoutStage, actor: &str) -> Result<()> {
        self.effect(
            actor,
            if request.staged {
                "code.stage"
            } else {
                "code.unstage"
            },
            move |checkout| {
                let root = checkout.git_root()?;
                let path = checkout.guard.mutation_path(&request.path)?;
                if path.rel != request.path
                    || path.real != root.join(&path.rel)
                    || path.real.is_dir()
                {
                    return Err(CoreError::Invalid(
                        "Choose one file to stage or unstage.".into(),
                    ));
                }
                // Keep the admission lock in this blocking task until Git releases the index.
                tokio::runtime::Handle::current().block_on(super::status::bounded(
                    super::status::DEADLINE,
                    git::set_checkout_stage(root, &path.rel, request.staged),
                ))
            },
        )
        .await
    }
}
