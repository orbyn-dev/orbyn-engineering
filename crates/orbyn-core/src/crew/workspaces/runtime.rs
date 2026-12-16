//! Bind a channel turn to the host's delegation record, never to MCP arguments.
use std::collections::HashMap;
use std::sync::Arc;

use orbyn_contracts::{CrewBotRole, RoleGrantScope};

use super::{Core, CoreError, ProvisionRoleWorkspaceRequest, Result, WorkspaceRole, now_ms};

pub(super) struct BoundWorkspace {
    project: String,
    thread: String,
    id: String,
    role: WorkspaceRole,
    tabs: HashMap<String, u64>,
    mapped: bool,
}

pub(crate) struct WorkspaceGuard {
    core: Arc<Core>,
    run: String,
    pub(crate) completed: bool,
}

impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        let bound = self
            .core
            .crew
            .takeovers
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.run);
        if let Some(bound) = bound {
            for tab in bound.tabs.into_keys() {
                let _ = self.core.previews.close(&bound.thread, &tab);
            }
            let _ = self.core.teardown_role_workspace_as(
                &bound.project,
                &bound.id,
                bound.mapped && !self.completed,
                "system",
            );
        }
    }
}

fn role_for_bot(role: &CrewBotRole) -> WorkspaceRole {
    match role {
        CrewBotRole::Tester => WorkspaceRole::Qa,
        CrewBotRole::Designer => WorkspaceRole::Designer,
        CrewBotRole::Builder => WorkspaceRole::Backend,
        // No configured workspace authority for custom or advisory bots.
        CrewBotRole::Reviewer
        | CrewBotRole::Architect
        | CrewBotRole::Researcher
        | CrewBotRole::Custom => WorkspaceRole::Reviewer,
    }
}

fn denied(reason: &str) -> CoreError {
    CoreError::PolicyDenied(reason.into())
}

impl Core {
    pub(super) fn detach_workspace_browser(&self, run: &str, id: &str) {
        let bound = {
            let mut runs = self
                .crew
                .takeovers
                .runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if runs.get(run).is_some_and(|bound| bound.id == id) {
                runs.remove(run)
            } else {
                None
            }
        };
        if let Some(bound) = bound {
            for tab in bound.tabs.into_keys() {
                let _ = self.previews.close(&bound.thread, &tab);
            }
        }
    }

    pub(crate) fn bind_channel_workspace(
        self: &Arc<Self>,
        project: &str,
        thread: &str,
        run: &str,
    ) -> Result<Option<WorkspaceGuard>> {
        if !self.config.crew_preview {
            return Ok(None);
        }
        let worker = self
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_by_child
            .get(thread)
            .map(|bot| {
                (
                    bot.project_id.clone(),
                    role_for_bot(&bot.role),
                    bot.worktree.clone(),
                    matches!(
                        bot.role,
                        CrewBotRole::Tester
                            | CrewBotRole::Designer
                            | CrewBotRole::Builder
                            | CrewBotRole::Reviewer
                    ),
                )
            });
        let Some((owner, role, worktree_path, mapped)) = worker else {
            return Ok(None);
        };
        if owner != project {
            return Err(denied("Crew workspace project mismatch."));
        }
        let workspace = self.provision_role_workspace(
            project,
            ProvisionRoleWorkspaceRequest {
                run_id: run.to_owned(),
                role,
                worktree_path,
                memory_budget_mb: None,
            },
        )?;
        self.crew
            .takeovers
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                run.to_owned(),
                BoundWorkspace {
                    project: owner,
                    thread: thread.to_owned(),
                    id: workspace.id,
                    role,
                    tabs: HashMap::new(),
                    mapped,
                },
            );
        Ok(Some(WorkspaceGuard {
            core: Arc::clone(self),
            run: run.to_owned(),
            completed: false,
        }))
    }

    pub(crate) fn crew_workspace_permit(
        &self,
        project: &str,
        thread: &str,
        run: &str,
        tool: &str,
    ) -> Result<Option<WorkspacePermit>> {
        let app = if tool.starts_with("orbyn_preview_") {
            "browser"
        } else if tool.starts_with("orbyn_pull_") || tool.starts_with("orbyn_issue_") {
            "github"
        } else {
            return Ok(None);
        };
        if !self.config.crew_preview {
            return Ok(None);
        }
        let bound = self
            .crew
            .takeovers
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(run)
            .map(|ws| {
                (
                    ws.mapped && ws.project == project && ws.thread == thread,
                    ws.id.clone(),
                    ws.role,
                )
            });
        let Some((matches, id, role)) = bound else {
            if self.is_channel_bot_thread(thread) {
                return Err(denied("No live Crew workspace for this turn."));
            }
            return Ok(None);
        };
        if !matches || (app == "browser" && !super::role_needs_browser_profile(role)) {
            return Err(denied("This Crew workspace cannot use this app."));
        }
        let scope = match tool {
            "orbyn_preview_list"
            | "orbyn_preview_status"
            | "orbyn_preview_snapshot"
            | "orbyn_preview_wait_for"
            | "orbyn_pull_list"
            | "orbyn_pull_request_list"
            | "orbyn_pull_request_read"
            | "orbyn_pull_request_checks"
            | "orbyn_pull_request_ci_logs"
            | "orbyn_issue_list"
            | "orbyn_issue_read"
            | "orbyn_issue_thread_list" => RoleGrantScope::Read,
            // A recording could continue across a human takeover.
            "orbyn_preview_recording_start" | "orbyn_preview_recording_stop" => {
                return Err(denied("Crew browser recording is unavailable."));
            }
            _ => RoleGrantScope::Write,
        };
        let permit = WorkspacePermit {
            app,
            epoch: if app == "browser" {
                self.crew
                    .takeovers
                    .can_automate(&id, now_ms())
                    .map_err(denied)?
            } else {
                0
            },
            id,
            project: project.to_owned(),
            run: run.to_owned(),
            role,
            scope,
        };
        permit.recheck(self)?;
        Ok(Some(permit))
    }
}

pub(crate) struct WorkspacePermit {
    app: &'static str,
    id: String,
    project: String,
    run: String,
    role: WorkspaceRole,
    scope: RoleGrantScope,
    epoch: u64,
}

impl WorkspacePermit {
    pub(crate) fn recheck(&self, core: &Core) -> Result<()> {
        if !core.check_role_app_access(&self.project, self.role, self.app, self.scope, None)? {
            return Err(denied("Missing or expired Crew app grant."));
        }
        let coordinator = &core.crew.takeovers;
        if !coordinator
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&self.run)
            .is_some_and(|ws| ws.id == self.id)
        {
            return Err(denied("Crew workspace ended."));
        }
        if self.app != "browser" {
            return Ok(());
        }
        if coordinator
            .can_automate(&self.id, now_ms())
            .map_err(denied)?
            != self.epoch
        {
            return Err(denied("Stale Crew browser command."));
        }
        coordinator.can_eval_or_screenshot(&self.id).map_err(denied)
    }

    pub(crate) fn owns(&self, core: &Core, tab: &str) -> bool {
        core.crew
            .takeovers
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&self.run)
            .is_some_and(|ws| ws.id == self.id && ws.tabs.get(tab) == Some(&self.epoch))
    }

    pub(crate) fn register(&self, core: &Core, tab: &str) -> Result<()> {
        self.recheck(core)?;
        let mut runs = core
            .crew
            .takeovers
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ws = runs
            .get_mut(&self.run)
            .filter(|ws| ws.id == self.id)
            .ok_or_else(|| denied("Crew workspace ended."))?;
        // Never expose a page that might hold a person's credentials after takeover.
        // Only a new isolated tab belongs to the new automation epoch.
        ws.tabs.insert(tab.to_owned(), self.epoch);
        Ok(())
    }
}
