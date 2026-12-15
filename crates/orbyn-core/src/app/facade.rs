//! High-level audit, source-control diff, usage sync, engine install, and shutdown methods on [`Core`].

use std::path::Path;

use crate::error::{CoreError, Result};
use crate::source_control::git;
use crate::store::AuditRecord;

use super::Core;

impl Core {
    /// Records a user action without exposing store types to transport.
    pub fn record_user_audit(
        &self,
        actor: &str,
        action: &str,
        target: &str,
        thread_id: &str,
        detail: serde_json::Value,
    ) -> Result<i64> {
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: action.to_owned(),
            target: target.to_owned(),
            decision: None,
            source: "user".to_owned(),
            thread_id: Some(thread_id.to_owned()),
            run_id: None,
            detail,
        })
    }

    /// Records a refused request to a person-only route. The row names the route pattern (and, for a handler-level refusal, the name of the field) and the caller class, and holds
    /// no body, header or token. `thread_id` is empty: a refusal belongs to no thread.
    pub fn record_person_route_refusal(
        &self,
        method: &str,
        route: &str,
        field: Option<&str>,
        caller: &str,
        code: &str,
    ) -> Result<i64> {
        let target = match field {
            Some(field) => format!("{method} {route} [{field}]"),
            None => format!("{method} {route}"),
        };
        self.store.append_audit(&AuditRecord {
            actor: caller.to_owned(),
            action: "person_route.refused".to_owned(),
            target,
            decision: Some(orbyn_contracts::PolicyEffect::Deny),
            source: "access".to_owned(),
            thread_id: None,
            run_id: None,
            detail: serde_json::json!({
                "route": route,
                "method": method,
                "field": field,
                "caller": caller,
                "code": code,
                "note": "A person-only route was refused. Repeats inside a minute write no new row.",
            }),
        })
    }

    pub async fn thread_diff(&self, thread_id: &str) -> Result<Vec<orbyn_contracts::FileDiff>> {
        let thread = self.scoped_thread(thread_id)?;
        let project = self.store.project(&thread.project_id)?;
        if !project.is_git {
            let Some(root) =
                crate::source_control::jj::root(Path::new(&thread.cwd), Path::new(&project.path))
            else {
                return Ok(Vec::new());
            };
            if !project.trusted {
                return Err(CoreError::FolderUntrusted);
            }
            return crate::source_control::jj::diff(&root).await;
        }
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let base = thread
            .worktree
            .as_ref()
            .map(|worktree| worktree.base.as_str());
        git::diff(Path::new(&thread.cwd), base).await
    }

    pub async fn staged_diff(&self, thread_id: &str) -> Result<Vec<orbyn_contracts::FileDiff>> {
        let thread = self.scoped_thread(thread_id)?;
        let project = self.store.project(&thread.project_id)?;
        if !project.is_git {
            return Ok(Vec::new());
        }
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        git::staged_diff(Path::new(&thread.cwd)).await
    }

    pub async fn unstage_hunk(
        &self,
        thread_id: &str,
        path: &str,
        patch: &str,
        actor: &str,
    ) -> Result<()> {
        let thread = self.scm_idle(thread_id)?;
        let project = self.store.project(&thread.project_id)?;
        if !project.is_git {
            return Err(CoreError::Invalid(
                "Unstaging is only available in Git repositories.".into(),
            ));
        }
        git::validate_unstage_hunk(path, patch)?;
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "git.unstage_hunk".into(),
            target: path.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: Some(thread.id.clone()),
            run_id: None,
            detail: serde_json::Value::Null,
        })?;
        git::unstage_hunk(Path::new(&thread.cwd), path, patch).await
    }

    /// The Jujutsu working-copy change of a thread's checkout, or `None` when it
    /// is not a jj checkout of its own. Reading lets jj snapshot, so it needs trust.
    pub async fn thread_jj_status(
        &self,
        thread_id: &str,
    ) -> Result<Option<orbyn_contracts::JjStatus>> {
        let thread = self.scoped_thread(thread_id)?;
        let project = self.store.project(&thread.project_id)?;
        if project.is_git {
            return Ok(None);
        }
        let Some(root) =
            crate::source_control::jj::root(Path::new(&thread.cwd), Path::new(&project.path))
        else {
            return Ok(None);
        };
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        crate::source_control::jj::status(&root).await.map(Some)
    }

    /// Publishes this machine's usage snapshot and refreshes peer snapshots when usage sync is active.
    pub async fn sync_usage_now(&self) -> Result<usize> {
        let settings = self.store.settings()?;
        if !self.account.is_usage_sync_active() {
            return Ok(0);
        }
        let snapshot = self
            .usage
            .local_snapshot(Some(&self.store), &settings)
            .await?;
        self.account.sync_usage_snapshot(&snapshot).await
    }

    /// Installs a missing engine using its official non-interactive installer.
    pub async fn install_engine(
        &self,
        id: &str,
        actor: &str,
    ) -> Result<orbyn_contracts::EngineStatus> {
        self.engines.install_engine(id, actor).await
    }

    /// Stops every engine, terminal and browser this process owns.
    pub async fn shutdown(&self) {
        self.runs.shutdown().await;
        self.setups.shutdown();
        self.terminals.close_all();
        self.code_terminals.close_all();
        self.previews.close_all();
        self.computer.shutdown().await;
        crate::operations::telemetry_export::finish().await;
    }
}
