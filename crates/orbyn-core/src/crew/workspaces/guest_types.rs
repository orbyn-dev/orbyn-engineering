//! Data types and error definitions for Guest Desktop Coordination (#4447 / C02).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex};

use orbyn_contracts::SessionWorkspaceMode;
use tokio::sync::watch;

use super::guest_desktop::{
    GuestDesktopError, GuestDesktopHandle, GuestFrameSnapshot, GuestResourceLimits,
};
use super::lease_manager::WorkspaceLeaseError;

pub(super) fn redact_secret_frame(frame: &mut GuestFrameSnapshot, secret_guard_blocked: bool) {
    if frame.redacted || secret_guard_blocked {
        frame.redacted = true;
        if frame.redact_reason.is_none() {
            frame.redact_reason = Some("Secret surface suppressed".into());
        }
        frame.jpeg_base64 = None;
        frame.pointer = None;
    }
}

/// Pause/epoch signal emitted to a guest worker on takeover or supervisor restart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AgentLeaseSignal {
    pub paused: bool,
    pub epoch: u64,
}

/// Errors returned by [`super::guest_coordinator::GuestDesktopCoordinator`].
#[derive(Debug, thiserror::Error)]
pub enum GuestControlError {
    #[error("personal desktop mode is forbidden in the guest desktop pool")]
    PersonalDesktopForbidden,
    #[error("guest desktop coordinator requires GuestDesktop mode, got {0:?}")]
    InvalidWorkspaceMode(SessionWorkspaceMode),
    #[error("guest desktops are unsupported on {platform}: {reason}")]
    UnsupportedPlatform { platform: String, reason: String },
    #[error("human takeover active on {workspace_id} by {controller_id} (epoch {takeover_epoch})")]
    HumanTakeoverActive {
        workspace_id: String,
        controller_id: String,
        takeover_epoch: u64,
    },
    #[error("replan required on {workspace_id} (gen {generation}, epoch {takeover_epoch})")]
    ReplanRequired {
        workspace_id: String,
        generation: u64,
        takeover_epoch: u64,
    },
    #[error(
        "guest {workspace_id} paused pending supervisor restart reconciliation (gen {generation})"
    )]
    PausedForReconciliation {
        workspace_id: String,
        generation: u64,
    },
    #[error("guest {workspace_id} is not paused for reconciliation")]
    NotPausedForReconciliation { workspace_id: String },
    #[error("stale guest generation for {workspace_id}: expected {expected}, got {actual}")]
    StaleGeneration {
        workspace_id: String,
        expected: u64,
        actual: u64,
    },
    #[error("stale takeover epoch for {workspace_id}: expected {expected}, got {actual}")]
    StaleTakeoverEpoch {
        workspace_id: String,
        expected: u64,
        actual: u64,
    },
    #[error("guest project mismatch: expected {expected}, got {actual}")]
    ProjectMismatch { expected: String, actual: String },
    #[error("guest workspace mismatch: expected {expected}, got {actual}")]
    WorkspaceMismatch { expected: String, actual: String },
    #[error("guest view token expired for workspace {workspace_id}")]
    TokenExpired { workspace_id: String },
    #[error("guest view token ttl_ms must be > 0")]
    InvalidTokenTtl,
    #[error("guest view token is invalid or revoked")]
    InvalidViewToken,
    #[error("invalid or revoked human controller lease")]
    InvalidControllerLease,
    #[error("guest workspace not found: {0}")]
    GuestNotFound(String),
    #[error(transparent)]
    Lease(#[from] WorkspaceLeaseError),
    #[error(transparent)]
    Backend(#[from] GuestDesktopError),
}

/// Request to allocate one isolated disposable guest desktop for a worker.
#[derive(Clone, Debug)]
pub struct AllocateGuestRequest {
    pub project_id: String,
    pub goal_id: String,
    pub task_id: String,
    pub attempt_number: u32,
    pub worker_id: String,
    pub worker_name: String,
    pub mode: SessionWorkspaceMode,
    pub expires_at: String,
    pub policy_revision: String,
    pub limits: GuestResourceLimits,
    pub display_width: u32,
    pub display_height: u32,
}

/// Metadata for an allocated isolated guest desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestAllocation {
    pub guest_id: String,
    pub workspace_id: String,
    pub project_id: String,
    pub worker_id: String,
    pub worker_name: String,
    pub generation: u64,
    pub takeover_epoch: u64,
    pub overlay_dir: PathBuf,
    pub limits: GuestResourceLimits,
}

/// Short-lived viewer subscription token bound to `(project_id, workspace_id, generation)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestViewToken {
    pub token_id: String,
    pub project_id: String,
    pub workspace_id: String,
    pub guest_id: String,
    pub generation: u64,
    pub viewer_id: String,
    pub expires_at_ms: u64,
}

/// Exclusive human controller lease returned by `GuestDesktopCoordinator::take_control`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestTakeoverLease {
    pub workspace_id: String,
    pub guest_id: String,
    pub controller_id: String,
    pub lease_id: String,
    pub takeover_epoch: u64,
    pub drained_in_flight: usize,
}

/// Result of releasing exclusive human control back to the worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestReleaseOutcome {
    pub workspace_id: String,
    pub guest_id: String,
    pub generation: u64,
    pub takeover_epoch: u64,
    pub requires_replan: bool,
}

/// Receipt returned when a guest desktop and its workspace lease are torn down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestTeardownReceipt {
    pub workspace_id: String,
    pub guest_id: String,
    pub generation: u64,
    pub overlay_removed: bool,
    pub lease_released: bool,
}

#[derive(Clone, Debug)]
pub(super) struct ActiveController {
    pub(super) controller_id: String,
    pub(super) lease_id: String,
}

pub(super) struct ManagedGuest {
    pub(super) handle: GuestDesktopHandle,
    pub(super) worker_name: String,
    pub(super) generation: u64,
    pub(super) takeover_epoch: u64,
    pub(super) active_controller: Option<ActiveController>,
    pub(super) draining_for_takeover: bool,
    pub(super) requires_replan: bool,
    pub(super) paused_for_reconciliation: bool,
    pub(super) in_flight_actions: usize,
    pub(super) agent_paused_tx: watch::Sender<AgentLeaseSignal>,
}

impl ManagedGuest {
    pub(super) fn to_allocation(&self) -> GuestAllocation {
        GuestAllocation {
            guest_id: self.handle.guest_id.clone(),
            workspace_id: self.handle.workspace_id.clone(),
            project_id: self.handle.project_id.clone(),
            worker_id: self.handle.worker_id.clone(),
            worker_name: self.worker_name.clone(),
            generation: self.generation,
            takeover_epoch: self.takeover_epoch,
            overlay_dir: self.handle.overlay_dir.clone(),
            limits: self.handle.limits,
        }
    }

    pub(super) fn emit_signal(&self, paused: bool) {
        let _ = self.agent_paused_tx.send(AgentLeaseSignal {
            paused,
            epoch: self.takeover_epoch,
        });
    }

    pub(super) fn check_worker_gate(
        &self,
        workspace_id: &str,
        generation: u64,
    ) -> Result<(), GuestControlError> {
        if self.generation != generation {
            return Err(GuestControlError::StaleGeneration {
                workspace_id: workspace_id.to_owned(),
                expected: self.generation,
                actual: generation,
            });
        }
        if self.paused_for_reconciliation {
            return Err(GuestControlError::PausedForReconciliation {
                workspace_id: workspace_id.to_owned(),
                generation: self.generation,
            });
        }
        if let Some(c) = &self.active_controller {
            return Err(GuestControlError::HumanTakeoverActive {
                workspace_id: workspace_id.to_owned(),
                controller_id: c.controller_id.clone(),
                takeover_epoch: self.takeover_epoch,
            });
        }
        if self.draining_for_takeover {
            return Err(GuestControlError::HumanTakeoverActive {
                workspace_id: workspace_id.to_owned(),
                controller_id: "pending".into(),
                takeover_epoch: self.takeover_epoch,
            });
        }
        Ok(())
    }

    pub(super) fn begin_takeover_drain(
        &mut self,
        workspace_id: &str,
    ) -> Result<usize, GuestControlError> {
        if self.paused_for_reconciliation {
            return Err(GuestControlError::PausedForReconciliation {
                workspace_id: workspace_id.to_owned(),
                generation: self.generation,
            });
        }
        if let Some(existing) = &self.active_controller {
            return Err(GuestControlError::HumanTakeoverActive {
                workspace_id: workspace_id.to_owned(),
                controller_id: existing.controller_id.clone(),
                takeover_epoch: self.takeover_epoch,
            });
        }
        if self.draining_for_takeover {
            return Err(GuestControlError::HumanTakeoverActive {
                workspace_id: workspace_id.to_owned(),
                controller_id: "pending".into(),
                takeover_epoch: self.takeover_epoch,
            });
        }
        self.draining_for_takeover = true;
        self.emit_signal(true);
        Ok(self.in_flight_actions)
    }

    pub(super) fn validate_human_controller(
        &self,
        workspace_id: &str,
        lease_id: &str,
        takeover_epoch: u64,
    ) -> Result<(String, String, u64), GuestControlError> {
        if self.paused_for_reconciliation {
            return Err(GuestControlError::PausedForReconciliation {
                workspace_id: workspace_id.to_owned(),
                generation: self.generation,
            });
        }
        let Some(c) = &self.active_controller else {
            return Err(GuestControlError::InvalidControllerLease);
        };
        if c.lease_id != lease_id {
            return Err(GuestControlError::InvalidControllerLease);
        }
        if self.takeover_epoch != takeover_epoch {
            return Err(GuestControlError::StaleTakeoverEpoch {
                workspace_id: workspace_id.to_owned(),
                expected: self.takeover_epoch,
                actual: takeover_epoch,
            });
        }
        Ok((
            self.handle.guest_id.clone(),
            c.controller_id.clone(),
            self.generation,
        ))
    }
}

/// RAII guard that decrements `in_flight_actions` and notifies `take_control` on drop.
pub(super) struct InFlightActionGuard<'a> {
    pub(super) state: &'a Mutex<CoordinatorState>,
    pub(super) cv: &'a Condvar,
    pub(super) workspace_id: String,
}

impl Drop for InFlightActionGuard<'_> {
    fn drop(&mut self) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(g) = guard.guests.get_mut(&self.workspace_id) {
            g.in_flight_actions = g.in_flight_actions.saturating_sub(1);
        }
        self.cv.notify_all();
    }
}

#[derive(Default)]
pub(super) struct CoordinatorState {
    pub(super) guests: HashMap<String, ManagedGuest>,
    pub(super) view_tokens: HashMap<String, GuestViewToken>,
    pub(super) focused_workspace_id: Option<String>,
    pub(super) supervisor_epoch: u64,
}

impl CoordinatorState {
    pub(super) fn guest(
        &self,
        project_id: &str,
        workspace_id: &str,
    ) -> Result<&ManagedGuest, GuestControlError> {
        let g = self
            .guests
            .get(workspace_id)
            .ok_or_else(|| GuestControlError::GuestNotFound(workspace_id.to_owned()))?;
        if g.handle.project_id != project_id {
            return Err(GuestControlError::ProjectMismatch {
                expected: g.handle.project_id.clone(),
                actual: project_id.to_owned(),
            });
        }
        Ok(g)
    }

    pub(super) fn guest_mut(
        &mut self,
        project_id: &str,
        workspace_id: &str,
    ) -> Result<&mut ManagedGuest, GuestControlError> {
        let g = self
            .guests
            .get_mut(workspace_id)
            .ok_or_else(|| GuestControlError::GuestNotFound(workspace_id.to_owned()))?;
        if g.handle.project_id != project_id {
            return Err(GuestControlError::ProjectMismatch {
                expected: g.handle.project_id.clone(),
                actual: project_id.to_owned(),
            });
        }
        Ok(g)
    }

    pub(super) fn remove_guest_for_teardown(
        &mut self,
        project_id: &str,
        workspace_id: &str,
    ) -> Result<(String, u64), GuestControlError> {
        let _ = self.guest(project_id, workspace_id)?;
        let g = self
            .guests
            .remove(workspace_id)
            .ok_or_else(|| GuestControlError::GuestNotFound(workspace_id.to_owned()))?;
        g.emit_signal(true);
        self.view_tokens
            .retain(|_, tok| tok.workspace_id != workspace_id);
        if self.focused_workspace_id.as_deref() == Some(workspace_id) {
            self.focused_workspace_id = None;
        }
        Ok((g.handle.guest_id, g.generation))
    }

    pub(super) fn sweep_expired_tokens(&mut self, now_ms: u64) {
        self.view_tokens.retain(|_, tok| now_ms < tok.expires_at_ms);
    }

    pub(super) fn validate_view_token(
        &mut self,
        token: &GuestViewToken,
        expected_project_id: &str,
        expected_workspace_id: &str,
        now_ms: u64,
    ) -> Result<(String, String, u64), GuestControlError> {
        let stored = self
            .view_tokens
            .get(&token.token_id)
            .cloned()
            .ok_or(GuestControlError::InvalidViewToken)?;
        if stored != *token {
            return Err(GuestControlError::InvalidViewToken);
        }
        if stored.project_id != expected_project_id {
            return Err(GuestControlError::ProjectMismatch {
                expected: stored.project_id,
                actual: expected_project_id.to_owned(),
            });
        }
        if stored.workspace_id != expected_workspace_id {
            return Err(GuestControlError::WorkspaceMismatch {
                expected: stored.workspace_id,
                actual: expected_workspace_id.to_owned(),
            });
        }
        if now_ms >= stored.expires_at_ms {
            self.sweep_expired_tokens(now_ms);
            return Err(GuestControlError::TokenExpired {
                workspace_id: stored.workspace_id,
            });
        }
        self.sweep_expired_tokens(now_ms);
        let g = self.guest(expected_project_id, &stored.workspace_id)?;
        if g.generation != stored.generation {
            return Err(GuestControlError::StaleGeneration {
                workspace_id: g.handle.workspace_id.clone(),
                expected: g.generation,
                actual: stored.generation,
            });
        }
        Ok((stored.workspace_id, g.handle.guest_id.clone(), g.generation))
    }
}
