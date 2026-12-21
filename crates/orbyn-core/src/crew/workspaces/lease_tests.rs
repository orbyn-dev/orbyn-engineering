//! Unit and integration tests for Scoped Worker Workspace Leases (#4436).

use orbyn_contracts::{CrewGoalAttempt, CrewGoalPlan, CrewGoalStep, SessionWorkspaceMode};

use super::lease_manager::{
    AcquireWorkspaceLease, WorkerWorkspaceLeaseManager, WorkspaceCapability, WorkspaceLeaseError,
    WorkspaceLeaseState,
};
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::crew::goal::CrewGoalStore;
use crate::store::NewThread;
use crate::util::{format_unix, unix_now};

fn future_expiry() -> String {
    format_unix(unix_now() + 3600)
}

fn browser_req(project: &str, goal: &str, worker: &str) -> AcquireWorkspaceLease {
    AcquireWorkspaceLease {
        workspace_id: None,
        project_id: project.into(),
        goal_id: goal.into(),
        task_id: format!("task-{worker}"),
        attempt_number: 1,
        worker_id: worker.into(),
        mode: SessionWorkspaceMode::Browser,
        parent_cwd: None,
        checkout: None,
        preview_tab_id: Some(format!("tab-{worker}")),
        expires_at: future_expiry(),
        policy_revision: "pol-v1".into(),
    }
}

#[test]
fn concurrent_same_origin_browser_leases_are_strictly_isolated() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());

    let lease_a = mgr
        .acquire(browser_req("proj-1", "goal-1", "worker-a"))
        .unwrap();
    let lease_b = mgr
        .acquire(browser_req("proj-1", "goal-1", "worker-b"))
        .unwrap();

    assert_ne!(lease_a.workspace_id, lease_b.workspace_id);
    assert_ne!(lease_a.generation, lease_b.generation);
    assert!(lease_b.generation > lease_a.generation);

    let profile_a = lease_a.profile_dir.as_ref().expect("worker-a profile_dir");
    let profile_b = lease_b.profile_dir.as_ref().expect("worker-b profile_dir");
    let dl_a = lease_a
        .downloads_dir
        .as_ref()
        .expect("worker-a downloads_dir");
    let dl_b = lease_b
        .downloads_dir
        .as_ref()
        .expect("worker-b downloads_dir");

    assert!(profile_a.is_dir(), "profile_a must exist on disk");
    assert!(profile_b.is_dir(), "profile_b must exist on disk");
    assert!(dl_a.is_dir(), "downloads_a must exist on disk");
    assert!(dl_b.is_dir(), "downloads_b must exist on disk");

    assert_ne!(profile_a, profile_b);
    assert_ne!(dl_a, dl_b);
    assert_ne!(profile_a, dl_a);
    assert_ne!(profile_b, dl_b);
    assert!(!profile_a.starts_with(profile_b));
    assert!(!profile_b.starts_with(profile_a));
    assert!(profile_a.ends_with("browser-profile"));
    assert!(profile_b.ends_with("browser-profile"));
}

#[test]
fn wrong_project_access_fails_for_view_act_and_pause() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());
    let lease = mgr
        .acquire(browser_req("proj-alpha", "goal-1", "worker-a"))
        .unwrap();
    let now = unix_now();

    for cap in [WorkspaceCapability::View, WorkspaceCapability::Act] {
        let err = mgr
            .authorize_dispatch(&lease.workspace_id, "proj-beta", lease.generation, cap, now)
            .unwrap_err();
        assert!(
            matches!(
                err,
                WorkspaceLeaseError::ProjectMismatch {
                    ref expected,
                    ref actual
                } if expected == "proj-alpha" && actual == "proj-beta"
            ),
            "expected ProjectMismatch for {cap:?}, got {err:?}"
        );
    }

    let pause_err = mgr
        .pause_worker(&lease.workspace_id, "proj-beta")
        .unwrap_err();
    assert!(matches!(
        pause_err,
        WorkspaceLeaseError::ProjectMismatch { .. }
    ));
}

#[test]
fn stale_generation_dispatch_fails_after_resume_or_reassignment() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());
    let lease = mgr
        .acquire(browser_req("proj-1", "goal-1", "worker-a"))
        .unwrap();
    let old_gen = lease.generation;
    let now = unix_now();

    mgr.pause_worker(&lease.workspace_id, "proj-1").unwrap();
    let resumed = mgr
        .resume_worker(&lease.workspace_id, "proj-1", "pol-v2")
        .unwrap();
    assert!(resumed.generation > old_gen);
    assert_eq!(resumed.policy_revision, "pol-v2");

    // Stale generation is fenced.
    let stale_err = mgr
        .authorize_dispatch(
            &lease.workspace_id,
            "proj-1",
            old_gen,
            WorkspaceCapability::Act,
            now,
        )
        .unwrap_err();
    assert!(matches!(
        stale_err,
        WorkspaceLeaseError::StaleGeneration { expected, actual }
            if expected == resumed.generation && actual == old_gen
    ));

    // Current generation succeeds.
    mgr.authorize_dispatch(
        &lease.workspace_id,
        "proj-1",
        resumed.generation,
        WorkspaceCapability::Act,
        now,
    )
    .unwrap();

    // Release + reassignment must also bump generation past previous lease.
    mgr.release(&lease.workspace_id, "proj-1", "reassign")
        .unwrap();
    let mut retry_req = browser_req("proj-1", "goal-1", "worker-a");
    retry_req.workspace_id = Some(lease.workspace_id.clone());
    retry_req.attempt_number = 2;
    let reassigned = mgr.acquire(retry_req).unwrap();
    assert!(reassigned.generation > resumed.generation);
    let err = mgr
        .authorize_dispatch(
            &reassigned.workspace_id,
            "proj-1",
            resumed.generation,
            WorkspaceCapability::Act,
            now,
        )
        .unwrap_err();
    assert!(matches!(err, WorkspaceLeaseError::StaleGeneration { .. }));
}

#[test]
fn pause_worker_a_blocks_act_allows_view_stop_and_leaves_worker_b_unaffected() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());
    let lease_a = mgr
        .acquire(browser_req("proj-1", "goal-1", "worker-a"))
        .unwrap();
    let lease_b = mgr
        .acquire(browser_req("proj-1", "goal-1", "worker-b"))
        .unwrap();
    let now = unix_now();

    let paused_a = mgr.pause_worker(&lease_a.workspace_id, "proj-1").unwrap();
    assert_eq!(paused_a.state, WorkspaceLeaseState::Paused);
    assert!(!paused_a.capabilities.can_act);
    assert!(paused_a.capabilities.can_view);
    assert!(paused_a.capabilities.can_stop);

    // Worker A cannot act while paused.
    let err = mgr
        .authorize_dispatch(
            &lease_a.workspace_id,
            "proj-1",
            lease_a.generation,
            WorkspaceCapability::Act,
            now,
        )
        .unwrap_err();
    assert!(matches!(
        err,
        WorkspaceLeaseError::CapabilityDenied {
            capability: "act",
            ..
        }
    ));

    // Worker A can still view and stop.
    mgr.authorize_dispatch(
        &lease_a.workspace_id,
        "proj-1",
        lease_a.generation,
        WorkspaceCapability::View,
        now,
    )
    .unwrap();
    mgr.authorize_dispatch(
        &lease_a.workspace_id,
        "proj-1",
        lease_a.generation,
        WorkspaceCapability::Stop,
        now,
    )
    .unwrap();

    // Worker B is completely unaffected and can still act.
    let active_b = mgr
        .authorize_dispatch(
            &lease_b.workspace_id,
            "proj-1",
            lease_b.generation,
            WorkspaceCapability::Act,
            now,
        )
        .unwrap();
    assert_eq!(active_b.state, WorkspaceLeaseState::Active);
    assert!(active_b.capabilities.can_act);
}

#[test]
fn personal_desktop_and_shared_parent_checkout_are_strictly_rejected() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());

    // Personal mode is strictly forbidden.
    let mut personal_req = browser_req("proj-1", "goal-1", "worker-a");
    personal_req.mode = SessionWorkspaceMode::Personal;
    let err = mgr.acquire(personal_req).unwrap_err();
    assert!(matches!(err, WorkspaceLeaseError::PersonalDesktopForbidden));

    // Code mode with missing checkout is rejected.
    let parent = dir.path().join("repo-main");
    std::fs::create_dir_all(&parent).unwrap();
    let missing_checkout = AcquireWorkspaceLease {
        workspace_id: None,
        project_id: "proj-1".into(),
        goal_id: "goal-1".into(),
        task_id: "task-1".into(),
        attempt_number: 1,
        worker_id: "worker-code".into(),
        mode: SessionWorkspaceMode::Code,
        parent_cwd: Some(parent.clone()),
        checkout: None,
        preview_tab_id: None,
        expires_at: future_expiry(),
        policy_revision: "pol-v1".into(),
    };
    assert!(matches!(
        mgr.acquire(missing_checkout).unwrap_err(),
        WorkspaceLeaseError::SharedCheckoutForbidden
    ));

    // Code mode with checkout equal to parent_cwd (even via non-normalized path) is rejected.
    let shared_checkout = AcquireWorkspaceLease {
        workspace_id: None,
        project_id: "proj-1".into(),
        goal_id: "goal-1".into(),
        task_id: "task-1".into(),
        attempt_number: 1,
        worker_id: "worker-code".into(),
        mode: SessionWorkspaceMode::Code,
        parent_cwd: Some(parent.clone()),
        checkout: Some(parent.join(".")),
        preview_tab_id: None,
        expires_at: future_expiry(),
        policy_revision: "pol-v1".into(),
    };
    assert!(matches!(
        mgr.acquire(shared_checkout).unwrap_err(),
        WorkspaceLeaseError::SharedCheckoutForbidden
    ));

    // Code mode with distinct isolated worktree succeeds.
    let wt = dir.path().join("wt-worker-code");
    std::fs::create_dir_all(&wt).unwrap();
    let isolated_code = AcquireWorkspaceLease {
        workspace_id: None,
        project_id: "proj-1".into(),
        goal_id: "goal-1".into(),
        task_id: "task-1".into(),
        attempt_number: 1,
        worker_id: "worker-code".into(),
        mode: SessionWorkspaceMode::Code,
        parent_cwd: Some(parent),
        checkout: Some(wt.clone()),
        preview_tab_id: None,
        expires_at: future_expiry(),
        policy_revision: "pol-v1".into(),
    };
    let lease = mgr.acquire(isolated_code).unwrap();
    assert_eq!(lease.mode, SessionWorkspaceMode::Code);
    assert_eq!(lease.checkout.as_deref(), Some(wt.as_path()));
}

#[test]
fn capacity_exhaustion_blocks_until_lease_is_released() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::with_max_concurrent(dir.path().to_path_buf(), 2);

    let l1 = mgr.acquire(browser_req("proj-1", "goal-1", "w1")).unwrap();
    let _l2 = mgr.acquire(browser_req("proj-1", "goal-1", "w2")).unwrap();

    let err = mgr
        .acquire(browser_req("proj-1", "goal-1", "w3"))
        .unwrap_err();
    assert!(matches!(
        err,
        WorkspaceLeaseError::CapacityExhausted {
            active: 2,
            limit: 2
        }
    ));

    // Releasing one lease frees a slot.
    mgr.release(&l1.workspace_id, "proj-1", "done").unwrap();
    let l3 = mgr.acquire(browser_req("proj-1", "goal-1", "w3")).unwrap();
    assert_eq!(l3.state, WorkspaceLeaseState::Active);
}

#[test]
fn release_and_crash_reconcile_clean_ephemeral_profiles_and_preserve_worktrees() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());
    let now = unix_now();

    // Unrelated worktree on disk that must NEVER be deleted.
    let worktree = dir.path().join("user-worktree-a");
    std::fs::create_dir_all(&worktree).unwrap();
    let sentinel = worktree.join("README.md");
    std::fs::write(&sentinel, "keep me").unwrap();

    let mut req_a = browser_req("proj-1", "goal-1", "worker-a");
    req_a.checkout = Some(worktree.clone());
    let lease_a = mgr.acquire(req_a).unwrap();
    let profile_a = lease_a.profile_dir.clone().unwrap();
    let downloads_a = lease_a.downloads_dir.clone().unwrap();
    std::fs::write(profile_a.join("cookies.db"), "ephemeral").unwrap();
    std::fs::write(downloads_a.join("report.pdf"), "ephemeral").unwrap();

    // Cancel / release cleans profile & downloads, revokes lease, leaves worktree intact.
    let receipt = mgr
        .release(&lease_a.workspace_id, "proj-1", "cancelled")
        .unwrap();
    assert_eq!(receipt.workspace_id, lease_a.workspace_id);
    assert_eq!(receipt.generation, lease_a.generation);
    assert!(receipt.cleaned_profile);
    assert!(!profile_a.exists());
    assert!(!downloads_a.exists());
    assert!(sentinel.exists(), "user worktree must remain untouched");

    let err = mgr
        .authorize_dispatch(
            &lease_a.workspace_id,
            "proj-1",
            lease_a.generation,
            WorkspaceCapability::View,
            now,
        )
        .unwrap_err();
    assert!(matches!(
        err,
        WorkspaceLeaseError::LeaseInactive {
            state: WorkspaceLeaseState::Released,
            ..
        }
    ));

    // Crash reconciliation cleans all active leases for a crashed worker and fences reconnection.
    let lease_b = mgr
        .acquire(browser_req("proj-1", "goal-1", "worker-crash"))
        .unwrap();
    let profile_b = lease_b.profile_dir.clone().unwrap();
    assert!(profile_b.exists());

    let receipts = mgr.crash_reconcile("proj-1", "worker-crash");
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].workspace_id, lease_b.workspace_id);
    assert!(receipts[0].cleaned_profile);
    assert!(!profile_b.exists());

    let err = mgr
        .authorize_dispatch(
            &lease_b.workspace_id,
            "proj-1",
            lease_b.generation,
            WorkspaceCapability::Act,
            now,
        )
        .unwrap_err();
    assert!(matches!(
        err,
        WorkspaceLeaseError::LeaseInactive {
            state: WorkspaceLeaseState::Failed,
            ..
        }
    ));

    // Replacement workspace for the same worker gets a strictly higher generation.
    let replacement = mgr
        .acquire(browser_req("proj-1", "goal-1", "worker-crash"))
        .unwrap();
    assert!(replacement.generation > lease_b.generation);
    assert!(sentinel.exists(), "user worktree must remain untouched");
}

#[test]
fn path_traversal_and_expired_leases_are_rejected() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());

    let mut bad_req = browser_req("proj-1", "../escape", "worker-a");
    bad_req.workspace_id = Some("ws-ok".into());
    assert!(matches!(
        mgr.acquire(bad_req).unwrap_err(),
        WorkspaceLeaseError::Invalid(_)
    ));

    let mut exp_req = browser_req("proj-1", "goal-1", "worker-exp");
    exp_req.expires_at = format_unix(unix_now() - 10);
    let lease = mgr.acquire(exp_req).unwrap();
    let err = mgr
        .authorize_dispatch(
            &lease.workspace_id,
            "proj-1",
            lease.generation,
            WorkspaceCapability::View,
            unix_now(),
        )
        .unwrap_err();
    assert!(matches!(err, WorkspaceLeaseError::LeaseExpired { .. }));
    assert!(
        mgr.active_for_worker("proj-1", "goal-1", None, "worker-exp")
            .is_none()
    );
}

#[tokio::test]
async fn session_view_projects_active_browser_lease_from_workspace_leases() {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    let core = Core::open(cfg).unwrap();
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Workspaces", false);
    core.store.trust_project(&project.id, "test").unwrap();
    let lead = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Lead".into(),
            engine: "alpha".into(),
            model: None,
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    let plan = CrewGoalPlan {
        objective: "Verify browser workspace lease projection".into(),
        acceptance: "Active browser lease appears on SessionWorker".into(),
        delivery: "patch".into(),
        steps: vec![
            CrewGoalStep {
                id: "step-work".into(),
                title: "Implement feature".into(),
                kind: "work".into(),
                depends_on: Vec::new(),
                ..Default::default()
            },
            CrewGoalStep {
                id: "step-qa".into(),
                title: "Run browser QA".into(),
                kind: "check".into(),
                depends_on: vec!["step-work".into()],
                ..Default::default()
            },
            CrewGoalStep {
                id: "step-review".into(),
                title: "Review changes".into(),
                kind: "review".into(),
                depends_on: vec!["step-qa".into()],
                ..Default::default()
            },
        ],
    };
    let goal = core.store.create_crew_goal(&lead.id, plan, None).unwrap();
    let task_id = "task-qa-browser".to_owned();
    core.store
        .mutate_latest_crew_goal(&lead.id, |g| {
            g.attempts = vec![CrewGoalAttempt {
                task_id: task_id.clone(),
                step_id: "step-qa".into(),
                attempt_number: Some(1),
                bot_id: "qa-browser".into(),
                bot_name: "QA Browser".into(),
                reason: "Run browser QA".into(),
                wait_reason: None,
                provider: Some("alpha".into()),
                model: Some("alpha-1".into()),
                effort: None,
                state: "running".into(),
                queued_at: "2026-12-21T10:00:00Z".into(),
                started_at: Some("2026-12-21T10:00:05Z".into()),
                ended_at: None,
                evidence: None,
                superseded_at: None,
                writer_head: None,
            }];
            Ok(true)
        })
        .unwrap();

    let lease = core
        .crew
        .workspace_leases
        .acquire(AcquireWorkspaceLease {
            workspace_id: Some("ws-browser-qa-1".into()),
            project_id: project.id.clone(),
            goal_id: goal.id.clone(),
            task_id,
            attempt_number: 1,
            worker_id: "qa-browser".into(),
            mode: SessionWorkspaceMode::Browser,
            parent_cwd: None,
            checkout: None,
            preview_tab_id: Some("tab-qa-42".into()),
            expires_at: future_expiry(),
            policy_revision: "pol-qa-v3".into(),
        })
        .unwrap();

    let view = core.crew_thread_session(&lead.id).await.unwrap();
    let worker = view
        .workers
        .iter()
        .find(|worker| worker.bot_id == "qa-browser")
        .expect("qa-browser worker in session view");
    let projected = worker
        .workspace
        .as_ref()
        .expect("projected browser workspace lease");

    assert_eq!(projected.workspace_id, "ws-browser-qa-1");
    assert_eq!(projected.mode, SessionWorkspaceMode::Browser);
    assert_eq!(projected.generation, lease.generation);
    assert_eq!(
        projected.profile_id.as_deref(),
        Some("crew-bp-ws-browser-qa-1")
    );
    assert_eq!(projected.preview_tab_id.as_deref(), Some("tab-qa-42"));
    assert_eq!(
        projected.expires_at.as_deref(),
        Some(lease.expires_at.as_str())
    );
    assert_eq!(projected.policy_revision.as_deref(), Some("pol-qa-v3"));
    assert_eq!(projected.checkout, None);

    // After releasing the lease, session_view no longer projects it.
    let _ = core
        .crew
        .workspace_leases
        .release(&lease.workspace_id, &project.id, "done")
        .unwrap();
    let view_after = core.crew_thread_session(&lead.id).await.unwrap();
    let worker_after = view_after
        .workers
        .iter()
        .find(|worker| worker.bot_id == "qa-browser")
        .expect("qa-browser worker after release");
    assert_eq!(worker_after.workspace, None);
}
