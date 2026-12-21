use orbyn_contracts::Thread;
use serde_json::{Value, json};

use super::super::preview::{page_act, wait_target};
use super::super::{number, text};
use crate::app::Core;
use crate::crew::workspaces::{BrowserTakeoverCoordinator, WorkspacePermit};
use crate::error::{CoreError, Result};

fn apply_secret_probes(
    coordinator: &BrowserTakeoverCoordinator,
    workspace: &str,
    probes: impl IntoIterator<Item = (String, Result<bool>)>,
) -> bool {
    let secret: Vec<String> = probes
        .into_iter()
        .filter_map(|(tab, probe)| (!matches!(probe, Ok(false))).then_some(tab))
        .collect();
    let blocked = !secret.is_empty();
    coordinator.replace_secret_tabs(workspace, secret);
    blocked
}
impl Core {
    /// Probes every live owned tab (plus an operation's target tab) and replaces the
    /// workspace SecretGuard state: clean tabs cannot hide another tab's credentials,
    /// closing the credential/last tab clears the flag, and probe errors fail closed.
    async fn refresh_workspace_secret_guard(
        &self,
        permit: Option<&WorkspacePermit>,
        thread_id: &str,
        extra_tab: Option<&str>,
    ) {
        let Some(permit) = permit else {
            return;
        };
        let workspace = permit.workspace_id().to_owned();
        let mut tabs: Vec<String> = self
            .previews
            .list(thread_id)
            .into_iter()
            .filter(|tab| permit.owns(self, &tab.id))
            .map(|tab| tab.id)
            .collect();
        if let Some(tab) = extra_tab
            && !tabs.iter().any(|id| id == tab)
        {
            tabs.push(tab.to_owned());
        }
        let mut probes = Vec::with_capacity(tabs.len());
        for tab in tabs {
            let probe = self.previews.secret_in_dom(thread_id, &tab).await;
            if let Err(error) = &probe {
                tracing::warn!(%error, %tab, %workspace, "SecretGuard DOM probe failed; failing closed");
            }
            probes.push((tab, probe));
        }
        let _ = apply_secret_probes(&self.crew.takeovers, &workspace, probes);
    }
    fn open_how_for_preview(
        &self,
        project_id: &str,
        permit: Option<&WorkspacePermit>,
    ) -> crate::browser::preview::OpenHow {
        let lease = permit.and_then(|p| {
            self.crew
                .workspace_leases
                .active_lease(p.workspace_id(), project_id)
        });
        crate::browser::preview::OpenHow {
            private: permit.is_some(),
            profile: None,
            workspace_mode: lease
                .as_ref()
                .map(|l| l.mode)
                .or_else(|| permit.map(|_| orbyn_contracts::SessionWorkspaceMode::Browser)),
            workspace_profile: lease
                .as_ref()
                .and_then(|l| l.profile_dir.clone())
                .or_else(|| permit.and_then(WorkspacePermit::browser_profile_dir)),
            workspace_id: lease
                .as_ref()
                .map(|l| l.workspace_id.clone())
                .or_else(|| permit.map(|p| p.workspace_id().to_owned())),
            workspace_generation: lease.as_ref().map_or(0, |l| l.generation),
        }
    }
    pub(super) async fn run_preview_tool(
        &self,
        own: &Thread,
        actor: &str,
        name: &str,
        args: &Value,
        permit: Option<&WorkspacePermit>,
    ) -> Result<Value> {
        let check = || permit.map_or(Ok(()), |permit| permit.recheck(self));
        let visible = |tab: &str| permit.is_none_or(|permit| permit.owns(self, tab));
        let own_tab = || {
            let tab = self.own_preview(own, args)?;
            if !visible(&tab) {
                return Err(CoreError::NotFound("preview".into()));
            }
            Ok(tab)
        };
        check()?;
        let mut guard_after: Option<String> = None;
        let result = match name {
            "orbyn_preview_list" => {
                let mut tabs = self.previews.list(&own.id);
                tabs.retain(|tab| visible(&tab.id));
                json!(tabs)
            }
            "orbyn_preview_open" => {
                let size = |key: &str| {
                    args.get(key)
                        .and_then(Value::as_u64)
                        .and_then(|value| u32::try_from(value).ok())
                };
                let url = text(args, "url")?;
                let opened = self.open_preview(
                    &own.id,
                    url,
                    (size("width"), size("height")),
                    actor,
                    self.open_how_for_preview(&own.project_id, permit),
                );
                let opened = opened.await?;
                // The agent asked for a page, not for a tab to retry in: a refused address is an error,
                // and the tab it would otherwise have to close is closed here.
                if let ("failed", Some(why)) = (opened.load.as_str(), &opened.load_error) {
                    let _ = self.previews.close(&own.id, &opened.id);
                    return Err(CoreError::Computer(format!(
                        "Couldn’t load {}: {} ({})",
                        why.url, why.reason, why.code
                    )));
                }
                if let Some(permit) = permit
                    && let Err(error) = permit.register(self, &opened.id)
                {
                    let _ = self.previews.close(&own.id, &opened.id);
                    return Err(error);
                }
                guard_after = Some(opened.id.clone());
                json!(opened)
            }
            "orbyn_preview_navigate" => {
                let tab = own_tab()?;
                if let Some(url) = args.get("url").and_then(Value::as_str) {
                    self.previews.wait_agent_turn(&own.id, &tab).await?;
                    check()?;
                    let moved = self.previews.navigate(&own.id, &tab, url).await?;
                    // A page the network refused is not a successful visit.
                    if let ("failed", Some(why)) = (moved.load.as_str(), &moved.load_error) {
                        return Err(CoreError::Computer(format!(
                            "Couldn’t load {}: {} ({})",
                            why.url, why.reason, why.code
                        )));
                    }
                    guard_after = Some(tab.clone());
                    json!(moved)
                } else {
                    let back = args.get("back").and_then(Value::as_bool);
                    let back = back.ok_or_else(|| {
                        CoreError::Invalid("Name a url, or back true or false.".into())
                    })?;
                    self.previews.wait_agent_turn(&own.id, &tab).await?;
                    check()?;
                    guard_after = Some(tab.clone());
                    json!(self.previews.step(&own.id, &tab, back).await?)
                }
            }
            "orbyn_preview_resize" => {
                let tab = own_tab()?;
                let side = |key: &str| {
                    u32::try_from(number(args, key)?)
                        .map_err(|_| CoreError::Invalid(format!("{key} is too large.")))
                };
                let (width, height) = (side("width")?, side("height")?);
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                check()?;
                json!(self.previews.resize(&own.id, &tab, width, height).await?)
            }
            "orbyn_preview_status" => {
                let tab = own_tab()?;
                let tabs = self.previews.list(&own.id);
                json!(tabs.into_iter().find(|view| view.id == tab))
            }
            "orbyn_preview_snapshot" => {
                let tab = own_tab()?;
                let max_elements = args.get("max_elements").and_then(Value::as_u64);
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                check()?;
                guard_after = Some(tab.clone());
                json!(self.previews.snapshot(&own.id, &tab, max_elements).await?)
            }
            "orbyn_preview_wait_for" => {
                let tab = own_tab()?;
                let (selector, wanted) = wait_target(args)?;
                let timeout = args.get("timeout_ms").and_then(Value::as_u64);
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                check()?;
                guard_after = Some(tab.clone());
                json!(
                    self.previews
                        .wait_for(
                            &own.id,
                            &tab,
                            selector.as_deref(),
                            wanted.as_deref(),
                            timeout,
                        )
                        .await?
                )
            }
            "orbyn_preview_act" => {
                let tab = own_tab()?;
                let step = page_act(args)?;
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                check()?;
                guard_after = Some(tab.clone());
                json!(self.previews.act(&own.id, &tab, &step).await?)
            }
            "orbyn_preview_evaluate" => {
                let tab = own_tab()?;
                let expression = text(args, "expression")?;
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                check()?;
                // JS eval is blocked while the page DOM currently holds credentials.
                self.refresh_workspace_secret_guard(permit, &own.id, Some(&tab))
                    .await;
                if let Some(permit) = permit {
                    permit.check_secret_guard(self)?;
                }
                check()?;
                guard_after = Some(tab.clone());
                json!(self.previews.evaluate(&own.id, &tab, expression).await?)
            }
            "orbyn_preview_set_appearance" => {
                let tab = own_tab()?;
                let view = orbyn_contracts::PreviewView {
                    zoom: None,
                    appearance: Some(text(args, "appearance")?.to_owned()),
                    mobile: None,
                };
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                check()?;
                json!(self.previews.set_view(&own.id, &tab, &view).await?)
            }
            "orbyn_preview_dialog" => {
                let tab = own_tab()?;
                let accept = args
                    .get("accept")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| CoreError::Invalid("Say whether to accept.".into()))?;
                let answer = args.get("text").and_then(Value::as_str);
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                check()?;
                let handled = self.previews.answer_dialog(&own.id, &tab, accept, answer);
                guard_after = Some(tab.clone());
                json!({ "handled": handled.await? })
            }
            "orbyn_preview_close" => {
                let tab = own_tab()?;
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                check()?;
                self.previews.close(&own.id, &tab)?;
                self.refresh_workspace_secret_guard(permit, &own.id, None)
                    .await;
                json!({ "closed": true })
            }
            "orbyn_preview_recording_start" => {
                let tab = own_tab()?;
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                check()?;
                self.start_preview_recording(&own.id, &tab, Default::default())?;
                json!({ "recording": true })
            }
            "orbyn_preview_recording_stop" => {
                let tab = own_tab()?;
                self.previews.wait_agent_turn(&own.id, &tab).await?;
                check()?;
                json!(self.previews.stop_recording(&own.id, &tab).await?)
            }
            other => return Err(CoreError::NotFound(format!("tool {other}"))),
        };
        check()?;
        if let Some(tab) = guard_after {
            self.refresh_workspace_secret_guard(permit, &own.id, Some(&tab))
                .await;
        }
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secret_guard_tracks_live_tabs_and_clears_after_last_close() {
        let c = BrowserTakeoverCoordinator::new();
        let probes = |items: Vec<(&str, Result<bool>)>| {
            items
                .into_iter()
                .map(|(t, r)| (t.to_owned(), r))
                .collect::<Vec<_>>()
        };
        assert!(apply_secret_probes(
            &c,
            "ws",
            probes(vec![("clean", Ok(false)), ("login", Ok(true))])
        ));
        assert!(c.status("ws", 0).secret_in_dom);
        assert!(!apply_secret_probes(
            &c,
            "ws",
            probes(vec![("clean", Ok(false))])
        ));
        assert!(!c.status("ws", 0).secret_in_dom);
        assert!(apply_secret_probes(
            &c,
            "ws",
            probes(vec![("login", Err(CoreError::Internal("probe".into())))])
        ));
        assert!(c.status("ws", 0).secret_in_dom);
    }

    #[test]
    fn open_how_for_preview_forwards_active_workspace_lease_id_and_generation() {
        use crate::CoreConfig;
        use crate::crew::workspaces::AcquireWorkspaceLease;
        use orbyn_contracts::SessionWorkspaceMode;

        let dir = crate::testing::TempDir::new();
        let cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        let core = Core::open(cfg).unwrap();
        let project_id = "proj-preview-lease";
        let expires_at = (crate::util::unix_now() + 3600).to_string();

        let lease = core
            .crew
            .workspace_leases
            .acquire(AcquireWorkspaceLease {
                workspace_id: Some("ws-browser-preview-1".into()),
                project_id: project_id.into(),
                goal_id: "goal-preview-1".into(),
                task_id: "task-preview-1".into(),
                attempt_number: 1,
                worker_id: "qa-browser".into(),
                mode: SessionWorkspaceMode::Browser,
                parent_cwd: None,
                checkout: None,
                preview_tab_id: None,
                expires_at,
                policy_revision: "pol-v1".into(),
            })
            .unwrap();
        assert_eq!(lease.generation, 1);

        let permit_profile = dir.path().join("permit-fallback-profile");
        let permit = WorkspacePermit::for_test(
            &lease.workspace_id,
            project_id,
            Some(permit_profile.clone()),
        );
        let how = core.open_how_for_preview(project_id, Some(&permit));
        assert!(how.private);
        assert_eq!(how.workspace_mode, Some(SessionWorkspaceMode::Browser));
        assert_eq!(how.workspace_id.as_deref(), Some("ws-browser-preview-1"));
        assert_eq!(how.workspace_generation, 1);
        // Active lease profile takes precedence over permit fallback profile.
        assert_eq!(how.workspace_profile, lease.profile_dir);

        // Cross-project lookup must fail closed and not leak the active lease's generation or profile.
        let how_other_project = core.open_how_for_preview("other-project", Some(&permit));
        assert_eq!(
            how_other_project.workspace_id.as_deref(),
            Some("ws-browser-preview-1")
        );
        assert_eq!(how_other_project.workspace_generation, 0);
        assert_eq!(
            how_other_project.workspace_profile,
            Some(permit_profile.clone())
        );

        // Expired lease must fail closed and not forward its generation.
        let expired_lease = core
            .crew
            .workspace_leases
            .acquire(AcquireWorkspaceLease {
                workspace_id: Some("ws-browser-expired-1".into()),
                project_id: project_id.into(),
                goal_id: "goal-preview-1".into(),
                task_id: "task-preview-expired".into(),
                attempt_number: 1,
                worker_id: "qa-expired".into(),
                mode: SessionWorkspaceMode::Browser,
                parent_cwd: None,
                checkout: None,
                preview_tab_id: None,
                expires_at: (crate::util::unix_now() - 60).to_string(),
                policy_revision: "pol-v1".into(),
            })
            .unwrap();
        let expired_permit =
            WorkspacePermit::for_test(&expired_lease.workspace_id, project_id, None);
        let how_expired = core.open_how_for_preview(project_id, Some(&expired_permit));
        assert_eq!(
            how_expired.workspace_id.as_deref(),
            Some("ws-browser-expired-1")
        );
        assert_eq!(how_expired.workspace_generation, 0);

        // Pausing + resuming bumps generation; OpenHow forwards the bumped generation.
        core.crew
            .workspace_leases
            .pause_worker(&lease.workspace_id, project_id)
            .unwrap();
        let resumed = core
            .crew
            .workspace_leases
            .resume_worker(&lease.workspace_id, project_id, "pol-v2")
            .unwrap();
        assert!(resumed.generation > lease.generation);

        let how_resumed = core.open_how_for_preview(project_id, Some(&permit));
        assert_eq!(
            how_resumed.workspace_id.as_deref(),
            Some("ws-browser-preview-1")
        );
        assert_eq!(how_resumed.workspace_generation, resumed.generation);

        // After lease release, OpenHow does not leak the released lease's generation.
        core.crew
            .workspace_leases
            .release(&lease.workspace_id, project_id, "done")
            .unwrap();
        let how_released = core.open_how_for_preview(project_id, Some(&permit));
        assert_eq!(
            how_released.workspace_id.as_deref(),
            Some("ws-browser-preview-1")
        );
        assert_eq!(how_released.workspace_generation, 0);

        // Without a permit, workspace isolation fields remain unset.
        let how_none = core.open_how_for_preview(project_id, None);
        assert!(!how_none.private);
        assert_eq!(how_none.workspace_mode, None);
        assert_eq!(how_none.workspace_id, None);
        assert_eq!(how_none.workspace_generation, 0);
    }
}
