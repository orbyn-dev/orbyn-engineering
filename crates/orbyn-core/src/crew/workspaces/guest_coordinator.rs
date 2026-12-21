//! Guest Desktop Coordinator: allocation, viewing, exclusive takeover, replan & restart (#4447).
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use orbyn_contracts::{SessionWorkspaceMode, WorkerPointerEvent};
use tokio::sync::watch;

use super::guest_desktop::{
    GuestDesktopBackend, GuestDesktopError, GuestDesktopPlatformSupport, GuestDesktopSpec,
    GuestFrameSnapshot, GuestInputAction,
};
use super::guest_types::{
    ActiveController, CoordinatorState, InFlightActionGuard, ManagedGuest, redact_secret_frame,
};
pub use super::guest_types::{
    AgentLeaseSignal, AllocateGuestRequest, GuestAllocation, GuestControlError,
    GuestReleaseOutcome, GuestTakeoverLease, GuestTeardownReceipt, GuestViewToken,
};
use super::lease_manager::{
    AcquireWorkspaceLease, WorkerWorkspaceLeaseManager, WorkspaceCapability,
};
use super::lease_types::sanitize_path_segment;
use super::takeover::BrowserTakeoverCoordinator;
use crate::util::new_id;

/// Maximum viewer token TTL (10 minutes) to enforce short-lived authenticated viewing.
pub const MAX_GUEST_VIEW_TOKEN_TTL_MS: u64 = 600_000;

/// Bounded wait for in-flight worker actions to drain during `take_control`.
const TAKEOVER_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// Coordinates isolated guest desktop allocation, viewing, exclusive human takeover,
/// replan gating, supervisor restart reconciliation, and full teardown.
pub struct GuestDesktopCoordinator<B: GuestDesktopBackend> {
    lease_manager: Arc<WorkerWorkspaceLeaseManager>,
    takeovers: Arc<BrowserTakeoverCoordinator>,
    backend: Arc<B>,
    overlay_root: PathBuf,
    state: Mutex<CoordinatorState>,
    in_flight_cv: Condvar,
}

impl<B: GuestDesktopBackend> GuestDesktopCoordinator<B> {
    pub fn new(
        lease_manager: Arc<WorkerWorkspaceLeaseManager>,
        takeovers: Arc<BrowserTakeoverCoordinator>,
        backend: Arc<B>,
        overlay_root: PathBuf,
    ) -> Self {
        Self {
            lease_manager,
            takeovers,
            backend,
            overlay_root,
            state: Mutex::new(CoordinatorState::default()),
            in_flight_cv: Condvar::new(),
        }
    }

    fn guest_id_for(
        &self,
        project_id: &str,
        workspace_id: &str,
    ) -> Result<String, GuestControlError> {
        Ok(self
            .lock_state()
            .guest(project_id, workspace_id)?
            .handle
            .guest_id
            .clone())
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, CoordinatorState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Allocates one isolated disposable guest desktop per active desktop worker.
    pub fn allocate_guest(
        &self,
        req: AllocateGuestRequest,
    ) -> Result<GuestAllocation, GuestControlError> {
        match req.mode {
            SessionWorkspaceMode::Personal => {
                return Err(GuestControlError::PersonalDesktopForbidden);
            }
            SessionWorkspaceMode::GuestDesktop => {}
            other => return Err(GuestControlError::InvalidWorkspaceMode(other)),
        }
        if let GuestDesktopPlatformSupport::Unsupported { platform, reason } =
            self.backend.platform_support()
        {
            return Err(GuestControlError::UnsupportedPlatform { platform, reason });
        }
        req.limits.validate()?;

        let lease = self.lease_manager.acquire(AcquireWorkspaceLease {
            workspace_id: None,
            project_id: req.project_id.clone(),
            goal_id: req.goal_id,
            task_id: req.task_id,
            attempt_number: req.attempt_number,
            worker_id: req.worker_id.clone(),
            mode: SessionWorkspaceMode::GuestDesktop,
            parent_cwd: None,
            checkout: None,
            preview_tab_id: None,
            expires_at: req.expires_at,
            policy_revision: req.policy_revision,
        })?;

        let overlay_dir = self
            .overlay_root
            .join(sanitize_path_segment(&lease.project_id, "project_id")?)
            .join(sanitize_path_segment(&lease.workspace_id, "workspace_id")?)
            .join(format!("gen-{}", lease.generation));
        let spec = GuestDesktopSpec {
            project_id: lease.project_id.clone(),
            workspace_id: lease.workspace_id.clone(),
            worker_id: lease.worker_id.clone(),
            generation: lease.generation,
            overlay_dir,
            limits: req.limits,
            display_width: req.display_width,
            display_height: req.display_height,
        };
        let handle = self.backend.provision(&spec).map_err(|err| {
            let _ = self.lease_manager.release(
                &lease.workspace_id,
                &lease.project_id,
                "provision_failed",
            );
            GuestControlError::Backend(err)
        })?;

        let (agent_paused_tx, _) = watch::channel(AgentLeaseSignal::default());
        let managed = ManagedGuest {
            handle,
            worker_name: req.worker_name,
            generation: lease.generation,
            takeover_epoch: 0,
            active_controller: None,
            draining_for_takeover: false,
            requires_replan: false,
            paused_for_reconciliation: false,
            in_flight_actions: 0,
            agent_paused_tx,
        };
        let allocation = managed.to_allocation();
        self.lock_state().guests.insert(lease.workspace_id, managed);
        Ok(allocation)
    }

    pub fn subscribe_lease_signal(
        &self,
        workspace_id: &str,
    ) -> Result<watch::Receiver<AgentLeaseSignal>, GuestControlError> {
        self.lock_state()
            .guests
            .get(workspace_id)
            .map(|g| g.agent_paused_tx.subscribe())
            .ok_or_else(|| GuestControlError::GuestNotFound(workspace_id.to_owned()))
    }

    pub fn set_focus(&self, project_id: &str, workspace_id: &str) -> Result<(), GuestControlError> {
        let mut guard = self.lock_state();
        let _ = guard.guest(project_id, workspace_id)?;
        guard.focused_workspace_id = Some(workspace_id.to_owned());
        Ok(())
    }

    pub fn focused_workspace(&self) -> Option<String> {
        self.lock_state().focused_workspace_id.clone()
    }

    /// Issues a short-lived view token bound to `(project_id, workspace_id, generation)`.
    pub fn issue_view_token(
        &self,
        project_id: &str,
        workspace_id: &str,
        viewer_id: &str,
        ttl_ms: u64,
        now_ms: u64,
    ) -> Result<GuestViewToken, GuestControlError> {
        if ttl_ms == 0 {
            return Err(GuestControlError::InvalidTokenTtl);
        }
        let mut guard = self.lock_state();
        guard.sweep_expired_tokens(now_ms);
        let g = guard.guest(project_id, workspace_id)?;
        let token = GuestViewToken {
            token_id: format!("gvt-{}", new_id()),
            project_id: g.handle.project_id.clone(),
            workspace_id: g.handle.workspace_id.clone(),
            guest_id: g.handle.guest_id.clone(),
            generation: g.generation,
            viewer_id: viewer_id.to_owned(),
            expires_at_ms: now_ms.saturating_add(ttl_ms.min(MAX_GUEST_VIEW_TOKEN_TTL_MS)),
        };
        guard
            .view_tokens
            .insert(token.token_id.clone(), token.clone());
        Ok(token)
    }

    /// Captures a frame for an authenticated viewer, enforcing token integrity, project,
    /// workspace, generation, expiry, live lease authorization, and `SecretGuard` redaction.
    pub fn view_frame(
        &self,
        token: &GuestViewToken,
        expected_project_id: &str,
        expected_workspace_id: &str,
        now_ms: u64,
    ) -> Result<GuestFrameSnapshot, GuestControlError> {
        let now_secs = i64::try_from(now_ms / 1000).unwrap_or(i64::MAX);
        let (guest_id, generation) = {
            let mut guard = self.lock_state();
            let (ws_id, guest_id, generation) = guard.validate_view_token(
                token,
                expected_project_id,
                expected_workspace_id,
                now_ms,
            )?;
            self.lease_manager.authorize_dispatch(
                &ws_id,
                expected_project_id,
                generation,
                WorkspaceCapability::View,
                now_secs,
            )?;
            (guest_id, generation)
        };
        let mut frame = self.backend.capture_frame(&guest_id, now_ms)?;
        frame.generation = generation;
        redact_secret_frame(
            &mut frame,
            self.takeovers
                .can_eval_or_screenshot(expected_workspace_id)
                .is_err(),
        );
        Ok(frame)
    }

    /// Dispatches a worker input action with RAII in-flight tracking, enforcing generation,
    /// reconciliation pause, exclusive takeover/drain, replan gating, and lease authorization.
    #[allow(clippy::too_many_arguments)]
    pub fn dispatch_worker_action(
        &self,
        project_id: &str,
        workspace_id: &str,
        generation: u64,
        action: &GuestInputAction,
        now_secs: i64,
        now_ms: u64,
    ) -> Result<Option<WorkerPointerEvent>, GuestControlError> {
        let (guest_id, worker_id, worker_name, current_gen, _in_flight) = {
            let mut guard = self.lock_state();
            let g = guard.guest_mut(project_id, workspace_id)?;
            g.check_worker_gate(workspace_id, generation)?;
            if self.takeovers.can_automate(workspace_id, now_ms).is_err() {
                return Err(GuestControlError::HumanTakeoverActive {
                    workspace_id: workspace_id.to_owned(),
                    controller_id: "unknown".into(),
                    takeover_epoch: g.takeover_epoch,
                });
            }
            if g.requires_replan {
                return Err(GuestControlError::ReplanRequired {
                    workspace_id: workspace_id.to_owned(),
                    generation: g.generation,
                    takeover_epoch: g.takeover_epoch,
                });
            }
            self.lease_manager.authorize_dispatch(
                workspace_id,
                project_id,
                g.generation,
                WorkspaceCapability::Act,
                now_secs,
            )?;
            g.in_flight_actions = g.in_flight_actions.saturating_add(1);
            let in_flight = InFlightActionGuard {
                state: &self.state,
                cv: &self.in_flight_cv,
                workspace_id: workspace_id.to_owned(),
            };
            (
                g.handle.guest_id.clone(),
                g.handle.worker_id.clone(),
                g.worker_name.clone(),
                g.generation,
                in_flight,
            )
        };
        let mut event =
            self.backend
                .dispatch_input(&guest_id, &worker_id, &worker_name, action, now_ms)?;
        if let Some(ptr) = event.as_mut() {
            ptr.generation = current_gen;
        }
        Ok(event)
    }

    /// Grants one exclusive human controller control of `workspace_id`, pausing the worker's
    /// `AgentLeaseSignal`, blocking new worker input, and draining live in-flight actions.
    pub fn take_control(
        &self,
        project_id: &str,
        workspace_id: &str,
        controller_id: &str,
        now_ms: u64,
    ) -> Result<GuestTakeoverLease, GuestControlError> {
        let mut guard = self.lock_state();
        let g = guard.guest_mut(project_id, workspace_id)?;
        let expected_epoch = g.takeover_epoch;
        let drained = g.begin_takeover_drain(workspace_id)?;
        let _ = g;

        let (mut guard, _) = self
            .in_flight_cv
            .wait_timeout_while(guard, TAKEOVER_DRAIN_TIMEOUT, |st| {
                st.guests
                    .get(workspace_id)
                    .is_some_and(|g| g.in_flight_actions > 0 && !g.paused_for_reconciliation)
            })
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let g = guard.guest_mut(project_id, workspace_id)?;
        if g.paused_for_reconciliation {
            g.draining_for_takeover = false;
            return Err(GuestControlError::PausedForReconciliation {
                workspace_id: workspace_id.to_owned(),
                generation: g.generation,
            });
        }
        if !g.draining_for_takeover
            || g.active_controller.is_some()
            || g.takeover_epoch != expected_epoch
        {
            return Err(GuestControlError::StaleTakeoverEpoch {
                workspace_id: workspace_id.to_owned(),
                expected: expected_epoch,
                actual: g.takeover_epoch,
            });
        }
        if g.in_flight_actions > 0 {
            g.draining_for_takeover = false;
            g.emit_signal(false);
            return Err(GuestDesktopError::BackendFailure(
                "timed out draining in-flight actions".into(),
            )
            .into());
        }
        if let Err(err) = self.lease_manager.pause_worker(workspace_id, project_id) {
            g.draining_for_takeover = false;
            g.emit_signal(false);
            return Err(err.into());
        }

        let (status, lease_id) = self
            .takeovers
            .take_control(workspace_id, controller_id, now_ms);
        g.draining_for_takeover = false;
        g.takeover_epoch = g.takeover_epoch.saturating_add(1).max(status.epoch);
        g.active_controller = Some(ActiveController {
            controller_id: controller_id.to_owned(),
            lease_id: lease_id.clone(),
        });
        g.emit_signal(true);

        Ok(GuestTakeoverLease {
            workspace_id: workspace_id.to_owned(),
            guest_id: g.handle.guest_id.clone(),
            controller_id: controller_id.to_owned(),
            lease_id,
            takeover_epoch: g.takeover_epoch,
            drained_in_flight: drained,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn dispatch_human_input(
        &self,
        project_id: &str,
        workspace_id: &str,
        lease_id: &str,
        takeover_epoch: u64,
        action: &GuestInputAction,
        now_ms: u64,
    ) -> Result<Option<WorkerPointerEvent>, GuestControlError> {
        let (guest_id, controller_id, current_gen) = {
            let guard = self.lock_state();
            guard
                .guest(project_id, workspace_id)?
                .validate_human_controller(workspace_id, lease_id, takeover_epoch)?
        };
        let mut event = self.backend.dispatch_input(
            &guest_id,
            &controller_id,
            &controller_id,
            action,
            now_ms,
        )?;
        if let Some(ptr) = event.as_mut() {
            ptr.generation = current_gen;
        }
        Ok(event)
    }

    /// Releases exclusive human control atomically under `state` lock, bumps `generation` and
    /// `takeover_epoch`, revokes the controller lease, and marks `requires_replan = true`.
    pub fn release_control(
        &self,
        project_id: &str,
        workspace_id: &str,
        lease_id: &str,
        new_policy_revision: &str,
    ) -> Result<GuestReleaseOutcome, GuestControlError> {
        let mut guard = self.lock_state();
        {
            let g = guard.guest(project_id, workspace_id)?;
            if !g
                .active_controller
                .as_ref()
                .is_some_and(|c| c.lease_id == lease_id)
            {
                return Err(GuestControlError::InvalidControllerLease);
            }
        }
        self.takeovers
            .verify_release_lease(workspace_id, Some(lease_id))
            .map_err(|_| GuestControlError::InvalidControllerLease)?;
        let resumed =
            self.lease_manager
                .resume_worker(workspace_id, project_id, new_policy_revision)?;
        self.takeovers
            .release_control(workspace_id, Some(lease_id))
            .map_err(|_| GuestControlError::InvalidControllerLease)?;

        let (guest_id, generation, takeover_epoch) = {
            let g = guard.guest_mut(project_id, workspace_id)?;
            g.active_controller = None;
            g.generation = resumed.generation;
            g.handle.generation = resumed.generation;
            g.takeover_epoch = g.takeover_epoch.saturating_add(1);
            g.requires_replan = true;
            g.emit_signal(false);
            (g.handle.guest_id.clone(), g.generation, g.takeover_epoch)
        };
        guard
            .view_tokens
            .retain(|_, tok| tok.workspace_id != workspace_id || tok.generation == generation);
        Ok(GuestReleaseOutcome {
            workspace_id: workspace_id.to_owned(),
            guest_id,
            generation,
            takeover_epoch,
            requires_replan: true,
        })
    }

    /// Worker observes current guest state and clears `requires_replan`, re-verifying
    /// generation, gate state, and `takeover_epoch` after capture.
    pub fn acknowledge_replan(
        &self,
        project_id: &str,
        workspace_id: &str,
        generation: u64,
        now_ms: u64,
    ) -> Result<GuestFrameSnapshot, GuestControlError> {
        let (guest_id, expected_epoch) = {
            let guard = self.lock_state();
            let g = guard.guest(project_id, workspace_id)?;
            g.check_worker_gate(workspace_id, generation)?;
            (g.handle.guest_id.clone(), g.takeover_epoch)
        };
        let mut observed = self.backend.capture_frame(&guest_id, now_ms)?;
        let mut guard = self.lock_state();
        let g = guard.guest_mut(project_id, workspace_id)?;
        g.check_worker_gate(workspace_id, generation)?;
        if g.takeover_epoch != expected_epoch {
            return Err(GuestControlError::StaleTakeoverEpoch {
                workspace_id: workspace_id.to_owned(),
                expected: g.takeover_epoch,
                actual: expected_epoch,
            });
        }
        g.requires_replan = false;
        observed.generation = g.generation;
        redact_secret_frame(
            &mut observed,
            self.takeovers.can_eval_or_screenshot(workspace_id).is_err(),
        );
        Ok(observed)
    }

    /// Reconciles live guests across a supervisor restart while holding `state` lock.
    pub fn on_supervisor_restart(&self) -> Vec<String> {
        let mut guard = self.lock_state();
        guard.supervisor_epoch = guard.supervisor_epoch.saturating_add(1);
        guard.view_tokens.clear();
        let mut paused = Vec::with_capacity(guard.guests.len());
        for (ws_id, g) in guard.guests.iter_mut() {
            g.active_controller = None;
            g.draining_for_takeover = false;
            g.paused_for_reconciliation = true;
            g.requires_replan = true;
            g.takeover_epoch = g.takeover_epoch.saturating_add(1);
            g.emit_signal(true);
            self.takeovers.remove_workspace(ws_id);
            let _ = self.lease_manager.pause_worker(ws_id, &g.handle.project_id);
            paused.push(ws_id.clone());
        }
        paused
    }

    /// Reconciles a paused guest after supervisor restart, requiring `paused_for_reconciliation`.
    pub fn reconcile_after_restart(
        &self,
        project_id: &str,
        workspace_id: &str,
        new_policy_revision: &str,
    ) -> Result<GuestAllocation, GuestControlError> {
        let mut guard = self.lock_state();
        {
            let g = guard.guest(project_id, workspace_id)?;
            if !g.paused_for_reconciliation {
                return Err(GuestControlError::NotPausedForReconciliation {
                    workspace_id: workspace_id.to_owned(),
                });
            }
        }
        let resumed =
            self.lease_manager
                .resume_worker(workspace_id, project_id, new_policy_revision)?;
        self.takeovers.remove_workspace(workspace_id);
        let g = guard.guest_mut(project_id, workspace_id)?;
        g.active_controller = None;
        g.draining_for_takeover = false;
        g.generation = resumed.generation;
        g.handle.generation = resumed.generation;
        g.paused_for_reconciliation = false;
        g.requires_replan = true;
        g.takeover_epoch = g.takeover_epoch.saturating_add(1);
        g.emit_signal(false);
        Ok(g.to_allocation())
    }

    pub fn write_guest_file(
        &self,
        project_id: &str,
        workspace_id: &str,
        rel_path: &str,
        contents: &[u8],
    ) -> Result<PathBuf, GuestControlError> {
        let guest_id = self.guest_id_for(project_id, workspace_id)?;
        Ok(self
            .backend
            .write_guest_file(&guest_id, rel_path, contents)?)
    }

    pub fn read_guest_file(
        &self,
        project_id: &str,
        workspace_id: &str,
        rel_path: &str,
    ) -> Result<Vec<u8>, GuestControlError> {
        let guest_id = self.guest_id_for(project_id, workspace_id)?;
        Ok(self.backend.read_guest_file(&guest_id, rel_path)?)
    }

    /// Tears down `workspace_id`, always releasing its lease even if backend teardown fails.
    pub fn teardown_guest(
        &self,
        project_id: &str,
        workspace_id: &str,
        reason: &str,
    ) -> Result<GuestTeardownReceipt, GuestControlError> {
        let (guest_id, generation) = self
            .lock_state()
            .remove_guest_for_teardown(project_id, workspace_id)?;
        self.in_flight_cv.notify_all();
        self.takeovers.remove_workspace(workspace_id);
        let backend_res = self.backend.teardown(&guest_id);
        let lease_released = self
            .lease_manager
            .release(workspace_id, project_id, reason)
            .is_ok();
        let overlay_removed = backend_res?;
        Ok(GuestTeardownReceipt {
            workspace_id: workspace_id.to_owned(),
            guest_id,
            generation,
            overlay_removed,
            lease_released,
        })
    }
}
