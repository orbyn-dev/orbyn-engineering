//! Scoped Worker Workspace Lease Manager (#4436).
//!
//! Enforces strict workspace isolation for parallel Crew workers:
//! - Strictly forbids `SessionWorkspaceMode::Personal` in the parallel worker pool.
//! - Rejects `SessionWorkspaceMode::Code` leases pointing at the shared parent checkout.
//! - Provisions isolated disposable browser profile + downloads directories under
//!   `<data_dir>/crew-workspaces/<safe_project>/<safe_goal>/<safe_worker>/<workspace_id>/`.
//! - Enforces monotonic `generation` fencing across retries, reassignments, and pause/resume.
//! - Isolates per-worker pause/resume so pausing Worker A never affects Worker B.
//! - Cleans up ephemeral browser state on release or crash reconciliation without ever
//!   touching user worktrees or unrelated directories.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use orbyn_contracts::{SessionWorkspaceLease, SessionWorkspaceMode};

use super::lease_types::parse_expiry_unix;
pub use super::lease_types::{
    AcquireWorkspaceLease, ReleaseReceipt, WorkerWorkspaceLease, WorkspaceCapabilities,
    WorkspaceCapability, WorkspaceLeaseError, WorkspaceLeaseState,
};
use crate::util::{canonicalize, new_id, unix_now};

/// Default upper bound on concurrently active/paused worker workspaces.
pub const DEFAULT_MAX_CONCURRENT_LEASES: usize = 4;
const MAX_SEGMENT_CHARS: usize = 128;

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

        let (profile_dir, downloads_dir) = if req.mode == SessionWorkspaceMode::Browser {
            let ws_dir =
                self.browser_workspace_dir(&safe_project, &safe_goal, &safe_worker, &workspace_id)?;
            let profile = ws_dir.join("browser-profile");
            let downloads = ws_dir.join("downloads");
            (Some(profile), Some(downloads))
        } else {
            (None, None)
        };

        let mut guard = self.lock_state();
        let active = guard.leases.values().filter(|l| l.is_live()).count();
        if active >= self.max_concurrent_leases {
            return Err(WorkspaceLeaseError::CapacityExhausted {
                active,
                limit: self.max_concurrent_leases,
            });
        }

        if let Some(profile) = profile_dir.as_deref() {
            std::fs::create_dir_all(profile)?;
        }
        if let Some(downloads) = downloads_dir.as_deref() {
            std::fs::create_dir_all(downloads)?;
        }

        let worker_key = worker_generation_key(&project_id, &worker_id);
        let prev_gen = guard
            .next_generation
            .max(
                guard
                    .workspace_generations
                    .get(&workspace_id)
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
        guard.next_generation = generation;
        guard
            .workspace_generations
            .insert(workspace_id.clone(), generation);
        guard.worker_generations.insert(worker_key, generation);

        let lease = WorkerWorkspaceLease {
            workspace_id: workspace_id.clone(),
            project_id,
            goal_id,
            task_id,
            attempt_number: req.attempt_number.max(1),
            worker_id,
            mode: req.mode,
            generation,
            expires_at,
            policy_revision: req.policy_revision,
            checkout,
            profile_dir,
            downloads_dir,
            preview_tab_id: req.preview_tab_id,
            capabilities: WorkspaceCapabilities::full(),
            state: WorkspaceLeaseState::Active,
        };
        guard.leases.insert(workspace_id, lease.clone());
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

    /// Releases a workspace lease and removes its disposable browser profile and downloads dirs.
    pub fn release(
        &self,
        workspace_id: &str,
        _reason: &str,
    ) -> Result<ReleaseReceipt, WorkspaceLeaseError> {
        let (generation, profile_dir, downloads_dir) = {
            let mut guard = self.lock_state();
            let lease = guard
                .leases
                .get_mut(workspace_id)
                .ok_or_else(|| WorkspaceLeaseError::LeaseNotFound(workspace_id.to_owned()))?;
            lease.state = WorkspaceLeaseState::Released;
            lease.capabilities = WorkspaceCapabilities::none();
            (
                lease.generation,
                lease.profile_dir.clone(),
                lease.downloads_dir.clone(),
            )
        };
        let cleaned_profile =
            self.cleanup_ephemeral_dirs(profile_dir.as_deref(), downloads_dir.as_deref());
        Ok(ReleaseReceipt {
            workspace_id: workspace_id.to_owned(),
            generation,
            cleaned_profile,
        })
    }

    /// Revokes and cleans up all live leases held by a crashed worker.
    pub fn crash_reconcile(&self, worker_id: &str) -> Vec<ReleaseReceipt> {
        let to_clean: Vec<(String, u64, Option<PathBuf>, Option<PathBuf>)> = {
            let mut guard = self.lock_state();
            let mut collected = Vec::new();
            let mut bumps = Vec::new();
            for lease in guard.leases.values_mut() {
                if lease.worker_id == worker_id && lease.is_live() {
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

        to_clean
            .into_iter()
            .map(|(workspace_id, generation, profile_dir, downloads_dir)| {
                let cleaned_profile =
                    self.cleanup_ephemeral_dirs(profile_dir.as_deref(), downloads_dir.as_deref());
                ReleaseReceipt {
                    workspace_id,
                    generation,
                    cleaned_profile,
                }
            })
            .collect()
    }

    /// Returns the active (or paused, non-expired) lease projected for `session_view`.
    pub fn active_for_worker(
        &self,
        project_id: &str,
        worker_id: &str,
    ) -> Option<SessionWorkspaceLease> {
        let now_secs = unix_now();
        let guard = self.lock_state();
        guard
            .leases
            .values()
            .filter(|lease| {
                lease.project_id == project_id
                    && lease.worker_id.eq_ignore_ascii_case(worker_id)
                    && lease.is_live()
                    && !lease.is_expired_at(now_secs)
            })
            .max_by_key(|lease| lease.generation)
            .map(WorkerWorkspaceLease::to_session_lease)
    }

    fn browser_workspace_dir(
        &self,
        safe_project: &str,
        safe_goal: &str,
        safe_worker: &str,
        safe_workspace: &str,
    ) -> Result<PathBuf, WorkspaceLeaseError> {
        let root = self.workspaces_root();
        let dir = root
            .join(safe_project)
            .join(safe_goal)
            .join(safe_worker)
            .join(safe_workspace);
        let rel = dir.strip_prefix(&root).map_err(|_| {
            WorkspaceLeaseError::Invalid("workspace path escapes crew-workspaces root".into())
        })?;
        if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(WorkspaceLeaseError::Invalid(
                "workspace path must contain only normal path segments".into(),
            ));
        }
        Ok(dir)
    }

    fn cleanup_ephemeral_dirs(
        &self,
        profile_dir: Option<&Path>,
        downloads_dir: Option<&Path>,
    ) -> bool {
        let root = self.workspaces_root();
        let mut cleaned = false;
        let mut parent_candidate: Option<PathBuf> = None;

        for dir in [profile_dir, downloads_dir].into_iter().flatten() {
            if is_strictly_under(&root, dir) && dir.exists() {
                if parent_candidate.is_none() {
                    parent_candidate = dir.parent().map(Path::to_path_buf);
                }
                if std::fs::remove_dir_all(dir).is_ok() {
                    cleaned = true;
                }
            }
        }
        if let Some(parent) = parent_candidate
            && is_strictly_under(&root, &parent)
        {
            let _ = std::fs::remove_dir(&parent);
        }
        cleaned
    }
}

fn worker_generation_key(project_id: &str, worker_id: &str) -> String {
    format!("{}:{}", project_id, worker_id.to_ascii_lowercase())
}

fn require_non_empty(value: &str, field: &str) -> Result<String, WorkspaceLeaseError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(WorkspaceLeaseError::Invalid(format!(
            "{field} must not be empty"
        )));
    }
    Ok(trimmed.to_owned())
}

fn sanitize_path_segment(value: &str, field: &str) -> Result<String, WorkspaceLeaseError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(WorkspaceLeaseError::Invalid(format!(
            "{field} must not be empty"
        )));
    }
    if trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(WorkspaceLeaseError::Invalid(format!(
            "{field} contains forbidden path traversal or control characters"
        )));
    }
    let sanitized: String = trimmed
        .chars()
        .take(MAX_SEGMENT_CHARS)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        return Err(WorkspaceLeaseError::Invalid(format!(
            "{field} produced an invalid path segment"
        )));
    }
    Ok(sanitized)
}

fn paths_equivalent(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (canonicalize(a), canonicalize(b)) {
        return ca == cb;
    }
    lexical_normalize(a) == lexical_normalize(b)
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn is_strictly_under(root: &Path, candidate: &Path) -> bool {
    let norm_root = lexical_normalize(root);
    let norm_cand = lexical_normalize(candidate);
    let Ok(rel) = norm_cand.strip_prefix(&norm_root) else {
        return false;
    };
    !rel.as_os_str().is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_)))
}
