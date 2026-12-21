//! Scoped Worker Workspace Lease Manager (#4436).
//!
//! Enforces strict workspace isolation for parallel Crew workers:
//! - Strictly forbids `SessionWorkspaceMode::Personal` in the parallel worker pool.
//! - Rejects `SessionWorkspaceMode::Code` leases pointing at the shared parent checkout or
//!   another live worker's checkout.
//! - Provisions isolated disposable browser profile + downloads directories under
//!   `<data_dir>/crew-workspaces/<safe_project>/<safe_goal>/<safe_worker>/<workspace_id>/gen-<generation>/`.
//! - Enforces monotonic `generation` fencing across retries, reassignments, and pause/resume.
//! - Isolates per-worker pause/resume so pausing Worker A never affects Worker B.
//! - Cleans up ephemeral browser state on release or crash reconciliation without ever
//!   touching user worktrees or unrelated directories.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use orbyn_contracts::{SessionWorkspaceLease, SessionWorkspaceMode};

pub use super::lease_types::{
    AcquireWorkspaceLease, ReleaseReceipt, WorkerWorkspaceLease, WorkspaceCapabilities,
    WorkspaceCapability, WorkspaceLeaseError, WorkspaceLeaseState,
};
use super::lease_types::{
    browser_workspace_dir, cleanup_ephemeral_dirs, parse_expiry_unix, paths_equivalent,
    require_non_empty, sanitize_path_segment, worker_generation_key,
};
use crate::util::{new_id, unix_now};

/// Default upper bound on concurrently active/paused worker workspaces.
pub const DEFAULT_MAX_CONCURRENT_LEASES: usize = 4;

#[derive(Default)]
struct LeaseState {
    leases: HashMap<String, WorkerWorkspaceLease>,
    next_generation: u64,
    workspace_generations: HashMap<String, u64>,
    worker_generations: HashMap<String, u64>,
}

/// Thread-safe manager for scoped, isolated worker workspace leases.
pub struct WorkerWorkspaceLeaseManager {
    data_dir: PathBuf,
    max_concurrent_leases: usize,
    state: Mutex<LeaseState>,
}

impl WorkerWorkspaceLeaseManager {
    /// Creates a lease manager with [`DEFAULT_MAX_CONCURRENT_LEASES`].
    pub fn new(data_dir: PathBuf) -> Self {
        Self::with_max_concurrent(data_dir, DEFAULT_MAX_CONCURRENT_LEASES)
    }

    /// Creates a lease manager with an explicit concurrency limit.
    pub fn with_max_concurrent(data_dir: PathBuf, max_concurrent_leases: usize) -> Self {
        Self {
            data_dir,
            max_concurrent_leases: max_concurrent_leases.max(1),
            state: Mutex::new(LeaseState::default()),
        }
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, LeaseState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn workspaces_root(&self) -> PathBuf {
        self.data_dir.join("crew-workspaces")
    }

    /// Acquires a new isolated workspace lease for a worker assignment.
    pub fn acquire(
        &self,
        req: AcquireWorkspaceLease,
    ) -> Result<WorkerWorkspaceLease, WorkspaceLeaseError> {
        if req.mode == SessionWorkspaceMode::Personal {
            return Err(WorkspaceLeaseError::PersonalDesktopForbidden);
        }
        let project_id = require_non_empty(&req.project_id, "project_id")?;
        let goal_id = require_non_empty(&req.goal_id, "goal_id")?;
        let task_id = require_non_empty(&req.task_id, "task_id")?;
        let worker_id = require_non_empty(&req.worker_id, "worker_id")?;
        let expires_at = require_non_empty(&req.expires_at, "expires_at")?;
        if parse_expiry_unix(&expires_at).is_none() {
            return Err(WorkspaceLeaseError::Invalid(
                "expires_at must be RFC3339 or unix epoch seconds".into(),
            ));
        }

        let checkout = match req.mode {
            SessionWorkspaceMode::Code => {
                let Some(path) = req.checkout else {
                    return Err(WorkspaceLeaseError::SharedCheckoutForbidden);
                };
                if path.to_string_lossy().trim().is_empty() {
                    return Err(WorkspaceLeaseError::SharedCheckoutForbidden);
                }
                if let Some(parent) = req.parent_cwd.as_deref()
                    && paths_equivalent(&path, parent)
                {
                    return Err(WorkspaceLeaseError::SharedCheckoutForbidden);
                }
                Some(path)
            }
            SessionWorkspaceMode::Browser | SessionWorkspaceMode::GuestDesktop => req.checkout,
            SessionWorkspaceMode::Personal => {
                return Err(WorkspaceLeaseError::PersonalDesktopForbidden);
            }
        };

        let safe_project = sanitize_path_segment(&project_id, "project_id")?;
        let safe_goal = sanitize_path_segment(&goal_id, "goal_id")?;
        let safe_worker = sanitize_path_segment(&worker_id, "worker_id")?;

        let workspace_id = match req.workspace_id {
            Some(explicit) => sanitize_path_segment(&explicit, "workspace_id")?,
            None => {
                let mode_tag = match req.mode {
                    SessionWorkspaceMode::Code => "code",
                    SessionWorkspaceMode::Browser => "browser",
                    SessionWorkspaceMode::GuestDesktop => "guest",
                    SessionWorkspaceMode::Personal => "personal",
                };
                format!("ws-{mode_tag}-{safe_worker}-{}", new_id())
            }
        };

        let now_secs = unix_now();
        let (result, expired_to_clean) = {
            let mut guard = self.lock_state();
            let expired_to_clean = sweep_expired_locked(&mut guard, now_secs);

            let outcome = self.acquire_locked(
                &mut guard,
                AcquireLocked {
                    workspace_id,
                    project_id,
                    goal_id,
                    task_id,
                    attempt_number: req.attempt_number,
                    worker_id,
                    mode: req.mode,
                    checkout,
                    preview_tab_id: req.preview_tab_id,
                    expires_at,
                    policy_revision: req.policy_revision,
                    safe_project,
                    safe_goal,
                    safe_worker,
                },
            );
            (outcome, expired_to_clean)
        };

        let root = self.workspaces_root();
        for (profile_dir, downloads_dir) in expired_to_clean {
            cleanup_ephemeral_dirs(&root, profile_dir.as_deref(), downloads_dir.as_deref());
        }
        result
    }

    fn acquire_locked(
        &self,
        guard: &mut LeaseState,
        req: AcquireLocked,
    ) -> Result<WorkerWorkspaceLease, WorkspaceLeaseError> {
        if let Some(existing) = guard.leases.get(&req.workspace_id) {
            if existing.project_id != req.project_id {
                return Err(WorkspaceLeaseError::ProjectMismatch {
                    expected: existing.project_id.clone(),
                    actual: req.project_id,
                });
            }
            if existing.is_live() {
                return Err(WorkspaceLeaseError::LeaseAlreadyActive {
                    workspace_id: req.workspace_id,
                });
            }
        }

        if req.mode == SessionWorkspaceMode::Code
            && let Some(new_checkout) = req.checkout.as_deref()
            && guard.leases.values().any(|existing| {
                existing.mode == SessionWorkspaceMode::Code
                    && existing.is_live()
                    && existing
                        .checkout
                        .as_deref()
                        .is_some_and(|p| paths_equivalent(p, new_checkout))
            })
        {
            return Err(WorkspaceLeaseError::SharedCheckoutForbidden);
        }

        let active = guard.leases.values().filter(|l| l.is_live()).count();
        if active >= self.max_concurrent_leases {
            return Err(WorkspaceLeaseError::CapacityExhausted {
                active,
                limit: self.max_concurrent_leases,
            });
        }

        let worker_key = worker_generation_key(&req.project_id, &req.worker_id);
        let prev_gen = guard
            .next_generation
            .max(
                guard
                    .workspace_generations
                    .get(&req.workspace_id)
                    .copied()
                    .unwrap_or(0),
            )
            .max(
                guard
                    .worker_generations
                    .get(&worker_key)
                    .copied()
                    .unwrap_or(0),
            );
        let generation = prev_gen
            .saturating_add(1)
            .max(u64::from(req.attempt_number.max(1)));

        let (profile_dir, downloads_dir) = if req.mode == SessionWorkspaceMode::Browser {
            let ws_dir = browser_workspace_dir(
                &self.workspaces_root(),
                &req.safe_project,
                &req.safe_goal,
                &req.safe_worker,
                &req.workspace_id,
                generation,
            )?;
            let profile = ws_dir.join("browser-profile");
            let downloads = ws_dir.join("downloads");
            std::fs::create_dir_all(&profile)?;
            std::fs::create_dir_all(&downloads)?;
            (Some(profile), Some(downloads))
        } else {
            (None, None)
        };

        guard.next_generation = generation;
        guard
            .workspace_generations
            .insert(req.workspace_id.clone(), generation);
        guard.worker_generations.insert(worker_key, generation);

        let lease = WorkerWorkspaceLease {
            workspace_id: req.workspace_id.clone(),
            project_id: req.project_id,
            goal_id: req.goal_id,
            task_id: req.task_id,
            attempt_number: req.attempt_number.max(1),
            worker_id: req.worker_id,
            mode: req.mode,
            generation,
            expires_at: req.expires_at,
            policy_revision: req.policy_revision,
            checkout: req.checkout,
            profile_dir,
            downloads_dir,
            preview_tab_id: req.preview_tab_id,
            capabilities: WorkspaceCapabilities::full(),
            state: WorkspaceLeaseState::Active,
        };
        guard.leases.insert(req.workspace_id, lease.clone());
        Ok(lease)
    }

    /// Validates that a dispatch targeting `workspace_id` is authorized at `now` (unix seconds).
    pub fn authorize_dispatch(
        &self,
        workspace_id: &str,
        project_id: &str,
        generation: u64,
        required_capability: WorkspaceCapability,
        now: i64,
    ) -> Result<WorkerWorkspaceLease, WorkspaceLeaseError> {
        let guard = self.lock_state();
        let lease = guard
            .leases
            .get(workspace_id)
            .ok_or_else(|| WorkspaceLeaseError::LeaseNotFound(workspace_id.to_owned()))?;

        if lease.project_id != project_id {
            return Err(WorkspaceLeaseError::ProjectMismatch {
                expected: lease.project_id.clone(),
                actual: project_id.to_owned(),
            });
        }
        if lease.generation != generation {
            return Err(WorkspaceLeaseError::StaleGeneration {
                expected: lease.generation,
                actual: generation,
            });
        }
        if lease.is_expired_at(now) {
            return Err(WorkspaceLeaseError::LeaseExpired {
                workspace_id: lease.workspace_id.clone(),
            });
        }

        match lease.state {
            WorkspaceLeaseState::Active => {
                if !lease.capabilities.allows(required_capability) {
                    return Err(WorkspaceLeaseError::CapabilityDenied {
                        workspace_id: lease.workspace_id.clone(),
                        capability: required_capability.as_str(),
                    });
                }
                Ok(lease.clone())
            }
            WorkspaceLeaseState::Paused => {
                if matches!(
                    required_capability,
                    WorkspaceCapability::View | WorkspaceCapability::Stop
                ) && lease.capabilities.allows(required_capability)
                {
                    Ok(lease.clone())
                } else {
                    Err(WorkspaceLeaseError::CapabilityDenied {
                        workspace_id: lease.workspace_id.clone(),
                        capability: required_capability.as_str(),
                    })
                }
            }
            WorkspaceLeaseState::Released | WorkspaceLeaseState::Failed => {
                Err(WorkspaceLeaseError::LeaseInactive {
                    workspace_id: lease.workspace_id.clone(),
                    state: lease.state,
                })
            }
        }
    }

    /// Pauses a single worker's workspace without affecting any other worker's lease.
    pub fn pause_worker(
        &self,
        workspace_id: &str,
        project_id: &str,
    ) -> Result<WorkerWorkspaceLease, WorkspaceLeaseError> {
        let mut guard = self.lock_state();
        let lease = guard
            .leases
            .get_mut(workspace_id)
            .ok_or_else(|| WorkspaceLeaseError::LeaseNotFound(workspace_id.to_owned()))?;
        if lease.project_id != project_id {
            return Err(WorkspaceLeaseError::ProjectMismatch {
                expected: lease.project_id.clone(),
                actual: project_id.to_owned(),
            });
        }
        if !lease.is_live() {
            return Err(WorkspaceLeaseError::LeaseInactive {
                workspace_id: lease.workspace_id.clone(),
                state: lease.state,
            });
        }
        lease.state = WorkspaceLeaseState::Paused;
        lease.capabilities = WorkspaceCapabilities::paused();
        Ok(lease.clone())
    }

    /// Resumes a paused worker's workspace, incrementing `generation` to fence pre-pause commands.
    pub fn resume_worker(
        &self,
        workspace_id: &str,
        project_id: &str,
        new_policy_revision: impl Into<String>,
    ) -> Result<WorkerWorkspaceLease, WorkspaceLeaseError> {
        let now_secs = unix_now();
        let mut guard = self.lock_state();
        let next_floor = guard.next_generation;
        let (worker_key, next_gen, updated) = {
            let lease = guard
                .leases
                .get_mut(workspace_id)
                .ok_or_else(|| WorkspaceLeaseError::LeaseNotFound(workspace_id.to_owned()))?;
            if lease.project_id != project_id {
                return Err(WorkspaceLeaseError::ProjectMismatch {
                    expected: lease.project_id.clone(),
                    actual: project_id.to_owned(),
                });
            }
            if lease.state != WorkspaceLeaseState::Paused {
                return Err(WorkspaceLeaseError::LeaseInactive {
                    workspace_id: lease.workspace_id.clone(),
                    state: lease.state,
                });
            }
            if lease.is_expired_at(now_secs) {
                return Err(WorkspaceLeaseError::LeaseExpired {
                    workspace_id: lease.workspace_id.clone(),
                });
            }
            lease.generation = lease.generation.max(next_floor).saturating_add(1);
            let policy = new_policy_revision.into();
            if !policy.trim().is_empty() {
                lease.policy_revision = policy;
            }
            lease.state = WorkspaceLeaseState::Active;
            lease.capabilities = WorkspaceCapabilities::full();
            (
                worker_generation_key(&lease.project_id, &lease.worker_id),
                lease.generation,
                lease.clone(),
            )
        };
        guard.next_generation = guard.next_generation.max(next_gen);
        guard
            .workspace_generations
            .insert(workspace_id.to_owned(), next_gen);
        guard.worker_generations.insert(worker_key, next_gen);
        Ok(updated)
    }

    /// Releases a project-scoped workspace lease and removes its disposable browser dirs.
    pub fn release(
        &self,
        workspace_id: &str,
        project_id: &str,
        _reason: &str,
    ) -> Result<ReleaseReceipt, WorkspaceLeaseError> {
        let (generation, profile_dir, downloads_dir) = {
            let mut guard = self.lock_state();
            let lease = guard
                .leases
                .get_mut(workspace_id)
                .ok_or_else(|| WorkspaceLeaseError::LeaseNotFound(workspace_id.to_owned()))?;
            if lease.project_id != project_id {
                return Err(WorkspaceLeaseError::ProjectMismatch {
                    expected: lease.project_id.clone(),
                    actual: project_id.to_owned(),
                });
            }
            lease.state = WorkspaceLeaseState::Released;
            lease.capabilities = WorkspaceCapabilities::none();
            (
                lease.generation,
                lease.profile_dir.clone(),
                lease.downloads_dir.clone(),
            )
        };
        let cleaned_profile = cleanup_ephemeral_dirs(
            &self.workspaces_root(),
            profile_dir.as_deref(),
            downloads_dir.as_deref(),
        );
        Ok(ReleaseReceipt {
            workspace_id: workspace_id.to_owned(),
            generation,
            cleaned_profile,
        })
    }

    /// Revokes and cleans up all live leases held by a crashed worker within `project_id`.
    pub fn crash_reconcile(&self, project_id: &str, worker_id: &str) -> Vec<ReleaseReceipt> {
        let to_clean: Vec<(String, u64, Option<PathBuf>, Option<PathBuf>)> = {
            let mut guard = self.lock_state();
            let mut collected = Vec::new();
            let mut bumps = Vec::new();
            for lease in guard.leases.values_mut() {
                if lease.project_id == project_id
                    && lease.worker_id.eq_ignore_ascii_case(worker_id)
                    && lease.is_live()
                {
                    lease.state = WorkspaceLeaseState::Failed;
                    lease.capabilities = WorkspaceCapabilities::none();
                    let next_floor = lease.generation.saturating_add(1);
                    bumps.push((
                        lease.workspace_id.clone(),
                        worker_generation_key(&lease.project_id, &lease.worker_id),
                        next_floor,
                    ));
                    collected.push((
                        lease.workspace_id.clone(),
                        lease.generation,
                        lease.profile_dir.clone(),
                        lease.downloads_dir.clone(),
                    ));
                }
            }
            for (ws_id, worker_key, floor) in bumps {
                let entry = guard.workspace_generations.entry(ws_id).or_insert(0);
                *entry = (*entry).max(floor);
                let worker_entry = guard.worker_generations.entry(worker_key).or_insert(0);
                *worker_entry = (*worker_entry).max(floor);
            }
            collected
        };

        let root = self.workspaces_root();
        to_clean
            .into_iter()
            .map(|(workspace_id, generation, profile_dir, downloads_dir)| {
                let cleaned_profile =
                    cleanup_ephemeral_dirs(&root, profile_dir.as_deref(), downloads_dir.as_deref());
                ReleaseReceipt {
                    workspace_id,
                    generation,
                    cleaned_profile,
                }
            })
            .collect()
    }

    /// Returns the active (or paused, non-expired) lease for `workspace_id` within `project_id`.
    pub fn active_lease(
        &self,
        workspace_id: &str,
        project_id: &str,
    ) -> Option<WorkerWorkspaceLease> {
        let now_secs = unix_now();
        let guard = self.lock_state();
        guard
            .leases
            .get(workspace_id)
            .filter(|lease| {
                lease.project_id == project_id && lease.is_live() && !lease.is_expired_at(now_secs)
            })
            .cloned()
    }

    /// Returns the active (or paused, non-expired) lease projected for `session_view`,
    /// scoped by `(project_id, goal_id, task_id, worker_id)`.
    pub fn active_for_worker(
        &self,
        project_id: &str,
        goal_id: &str,
        task_id: Option<&str>,
        worker_id: &str,
    ) -> Option<SessionWorkspaceLease> {
        let now_secs = unix_now();
        let guard = self.lock_state();
        guard
            .leases
            .values()
            .filter(|lease| {
                lease.project_id == project_id
                    && lease.goal_id == goal_id
                    && lease.worker_id.eq_ignore_ascii_case(worker_id)
                    && task_id.is_none_or(|tid| lease.task_id == tid)
                    && lease.is_live()
                    && !lease.is_expired_at(now_secs)
            })
            .max_by_key(|lease| lease.generation)
            .map(WorkerWorkspaceLease::to_session_lease)
    }
}

struct AcquireLocked {
    workspace_id: String,
    project_id: String,
    goal_id: String,
    task_id: String,
    attempt_number: u32,
    worker_id: String,
    mode: SessionWorkspaceMode,
    checkout: Option<PathBuf>,
    preview_tab_id: Option<String>,
    expires_at: String,
    policy_revision: String,
    safe_project: String,
    safe_goal: String,
    safe_worker: String,
}

fn sweep_expired_locked(
    guard: &mut LeaseState,
    now_secs: i64,
) -> Vec<(Option<PathBuf>, Option<PathBuf>)> {
    let mut expired_dirs = Vec::new();
    for lease in guard.leases.values_mut() {
        if lease.is_live() && lease.is_expired_at(now_secs) {
            lease.state = WorkspaceLeaseState::Released;
            lease.capabilities = WorkspaceCapabilities::none();
            expired_dirs.push((lease.profile_dir.clone(), lease.downloads_dir.clone()));
        }
    }
    expired_dirs
}
