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
        // Stop new Kernel admissions, cancel in-flight registered reads and dispose ready plugins
        // before the subsystems they read from are closed. Idempotent with the registry Drop.
        if self.kernel.has_in_flight()
            && tokio::runtime::Handle::try_current()
                .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
        {
            tokio::task::block_in_place(|| self.kernel.shutdown());
        } else {
            self.kernel.shutdown();
        }
        self.engines.shutdown();
        self.runs.shutdown().await;
        self.setups.shutdown();
        self.terminals.close_all();
        self.code_terminals.close_all();
        self.previews.close_all();
        self.stop_live_talker().await;
        self.computer.shutdown().await;
        crate::operations::telemetry_export::finish().await;
        self.store.optimize();
    }

    fn cursor_host_pool(&self) -> Result<std::sync::Arc<crate::agents::driver::host::Pool>> {
        self.engines.cursor_host_pool().ok_or_else(|| {
            CoreError::EngineUnavailable("The Cursor engine host is not active.".into())
        })
    }

    fn stop_cursor_instance_runs(&self, instance_id: Option<&str>) -> usize {
        let Some(target) =
            instance_id.filter(|id| !id.is_empty() && *id != "default" && *id != "cursor")
        else {
            return self.stop_engine_runs("cursor");
        };
        let Ok(runs) = self.store.active_run_engines() else {
            return 0;
        };
        let mut stopped = 0;
        for (run_id, engine) in runs {
            if engine == target && self.runs.cancel(&run_id).is_ok() {
                stopped += 1;
            }
        }
        stopped
    }

    fn normalize_cursor_instance_id(instance_id: Option<&str>) -> Result<Option<String>> {
        let id = crate::agents::driver::host::cursor::validate_instance_id(instance_id)?;
        Ok(match id.as_deref() {
            Some("cursor") | Some("default") => None,
            _ => id,
        })
    }

    /// Option B per-instance Cursor browser sign-in status. Never returns API keys or tokens.
    pub async fn cursor_auth_status(
        &self,
        instance_id: Option<&str>,
    ) -> Result<orbyn_contracts::CursorAuthStatus> {
        let id = Self::normalize_cursor_instance_id(instance_id)?;
        let state_dir = crate::agents::driver::host::cursor::ensure_state_dir(
            &self.config.data_dir,
            id.as_deref(),
        )?;
        let pool = self.cursor_host_pool()?;
        crate::agents::driver::host::cursor::auth_status(&pool, id.as_deref(), Some(&state_dir))
            .await
    }

    /// Starts Option B per-instance Cursor browser sign-in, returning the browser URL when pending.
    pub async fn cursor_auth_login(
        &self,
        instance_id: Option<&str>,
        open_browser: bool,
    ) -> Result<orbyn_contracts::CursorAuthLoginStart> {
        let id = Self::normalize_cursor_instance_id(instance_id)?;
        let state_dir = crate::agents::driver::host::cursor::ensure_state_dir(
            &self.config.data_dir,
            id.as_deref(),
        )?;
        let pool = self.cursor_host_pool()?;
        crate::agents::driver::host::cursor::auth_login(
            &pool,
            id.as_deref(),
            Some(&state_dir),
            open_browser,
        )
        .await
    }

    /// Stops running Cursor threads for the instance before clearing its saved browser credentials.
    pub async fn cursor_auth_logout(
        &self,
        instance_id: Option<&str>,
    ) -> Result<orbyn_contracts::CursorAuthLogoutResponse> {
        let id = Self::normalize_cursor_instance_id(instance_id)?;
        let state_dir = crate::agents::driver::host::cursor::ensure_state_dir(
            &self.config.data_dir,
            id.as_deref(),
        )?;
        let pool = self.cursor_host_pool()?;
        let stopped = self.stop_cursor_instance_runs(id.as_deref());
        let (status, cleared) = crate::agents::driver::host::cursor::auth_logout(
            &pool,
            id.as_deref(),
            Some(&state_dir),
        )
        .await?;
        Ok(orbyn_contracts::CursorAuthLogoutResponse {
            status,
            cleared,
            stopped: u32::try_from(stopped).unwrap_or(u32::MAX),
            instance_id: id,
        })
    }

    /// Cancels an in-progress Cursor browser sign-in flow for the instance.
    pub async fn cursor_auth_cancel(
        &self,
        instance_id: Option<&str>,
    ) -> Result<orbyn_contracts::CursorAuthCancelResponse> {
        let id = Self::normalize_cursor_instance_id(instance_id)?;
        let state_dir = crate::agents::driver::host::cursor::ensure_state_dir(
            &self.config.data_dir,
            id.as_deref(),
        )?;
        let pool = self.cursor_host_pool()?;
        let cancelled = crate::agents::driver::host::cursor::auth_cancel(
            &pool,
            id.as_deref(),
            Some(&state_dir),
        )
        .await?;
        Ok(orbyn_contracts::CursorAuthCancelResponse {
            cancelled,
            instance_id: id,
        })
    }

    /// Discovers Cursor skills from the workspace and user directories via the Cursor engine host.
    pub async fn cursor_skills(&self, cwd: Option<&Path>) -> Result<Vec<serde_json::Value>> {
        let pool = self.cursor_host_pool()?;
        crate::agents::driver::host::cursor::skills(&pool, cwd).await
    }
}
