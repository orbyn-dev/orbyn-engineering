//! Regression tests for #4436 pre-PR review findings (Findings 1–7).

use orbyn_contracts::SessionWorkspaceMode;

use super::lease_manager::{
    AcquireWorkspaceLease, WorkerWorkspaceLeaseManager, WorkspaceLeaseError, WorkspaceLeaseState,
};
use crate::util::{format_unix, unix_now};

fn future_expiry() -> String {
    format_unix(unix_now() + 3600)
}

fn browser_req(project: &str, goal: &str, task: &str, worker: &str) -> AcquireWorkspaceLease {
    AcquireWorkspaceLease {
        workspace_id: None,
        project_id: project.into(),
        goal_id: goal.into(),
        task_id: task.into(),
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
fn duplicate_live_workspace_id_and_cross_project_overwrite_are_rejected() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());

    let mut req_a = browser_req("proj-a", "goal-1", "task-1", "worker-a");
    req_a.workspace_id = Some("ws-shared-id".into());
    let lease = mgr.acquire(req_a).unwrap();
    assert_eq!(lease.state, WorkspaceLeaseState::Active);

    // Same project, same live workspace_id -> LeaseAlreadyActive.
    let mut dup_req = browser_req("proj-a", "goal-1", "task-2", "worker-a");
    dup_req.workspace_id = Some("ws-shared-id".into());
    assert!(matches!(
        mgr.acquire(dup_req).unwrap_err(),
        WorkspaceLeaseError::LeaseAlreadyActive { ref workspace_id } if workspace_id == "ws-shared-id"
    ));

    // Different project, same workspace_id -> ProjectMismatch (even after release).
    let mut cross_req = browser_req("proj-b", "goal-1", "task-1", "worker-b");
    cross_req.workspace_id = Some("ws-shared-id".into());
    assert!(matches!(
        mgr.acquire(cross_req.clone()).unwrap_err(),
        WorkspaceLeaseError::ProjectMismatch { ref expected, ref actual }
            if expected == "proj-a" && actual == "proj-b"
    ));

    // Release with wrong project_id is rejected.
    assert!(matches!(
        mgr.release("ws-shared-id", "proj-b", "wrong-project")
            .unwrap_err(),
        WorkspaceLeaseError::ProjectMismatch { .. }
    ));

    // Release with correct project_id succeeds, yet cross-project re-acquire still fails.
    mgr.release("ws-shared-id", "proj-a", "done").unwrap();
    assert!(matches!(
        mgr.acquire(cross_req).unwrap_err(),
        WorkspaceLeaseError::ProjectMismatch { .. }
    ));
}

#[test]
fn crash_reconcile_is_project_scoped_and_case_insensitive_on_worker_id() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());

    let lease_a = mgr
        .acquire(browser_req("proj-a", "goal-1", "task-a", "Worker-One"))
        .unwrap();
    let lease_b = mgr
        .acquire(browser_req("proj-b", "goal-1", "task-b", "worker-one"))
        .unwrap();

    // Reconcile Project A using lowercase worker_id matches "Worker-One" in Project A only.
    let receipts = mgr.crash_reconcile("proj-a", "worker-one");
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].workspace_id, lease_a.workspace_id);
    assert!(receipts[0].cleaned_profile);

    // Project B's same-named worker stays completely healthy and active.
    let active_b = mgr
        .active_for_worker("proj-b", "goal-1", Some("task-b"), "worker-one")
        .expect("project B worker must remain active");
    assert_eq!(active_b.workspace_id, lease_b.workspace_id);
    assert!(lease_b.profile_dir.as_ref().unwrap().is_dir());
}

#[test]
fn active_for_worker_isolates_by_goal_id_and_task_id() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());

    let g1 = mgr
        .acquire(browser_req("proj-1", "goal-1", "task-1", "qa-bot"))
        .unwrap();
    let g2 = mgr
        .acquire(browser_req("proj-1", "goal-2", "task-2", "qa-bot"))
        .unwrap();

    let found_g1 = mgr
        .active_for_worker("proj-1", "goal-1", Some("task-1"), "qa-bot")
        .expect("goal-1 lease");
    assert_eq!(found_g1.workspace_id, g1.workspace_id);

    let found_g2 = mgr
        .active_for_worker("proj-1", "goal-2", Some("task-2"), "qa-bot")
        .expect("goal-2 lease");
    assert_eq!(found_g2.workspace_id, g2.workspace_id);

    // Wrong task_id or goal_id never leaks another goal's lease.
    assert!(
        mgr.active_for_worker("proj-1", "goal-1", Some("task-2"), "qa-bot")
            .is_none()
    );
    assert!(
        mgr.active_for_worker("proj-1", "goal-3", None, "qa-bot")
            .is_none()
    );
}

#[test]
fn sanitization_avoids_collisions_and_rejects_windows_reserved_names() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());

    let lease_dot = mgr
        .acquire(browser_req("proj.1", "goal-1", "task-1", "worker-a"))
        .unwrap();
    let lease_colon = mgr
        .acquire(browser_req("proj:1", "goal-1", "task-2", "worker-a"))
        .unwrap();

    let profile_dot = lease_dot.profile_dir.as_ref().unwrap();
    let profile_colon = lease_colon.profile_dir.as_ref().unwrap();
    assert_ne!(profile_dot, profile_colon);
    // Parent project segments themselves must be distinct (hashed suffix).
    let root = dir.path().join("crew-workspaces");
    let seg_dot = profile_dot
        .strip_prefix(&root)
        .unwrap()
        .components()
        .next()
        .unwrap();
    let seg_colon = profile_colon
        .strip_prefix(&root)
        .unwrap()
        .components()
        .next()
        .unwrap();
    assert_ne!(seg_dot, seg_colon);

    for reserved in ["CON", "nul", "COM1", "lpt9", "PRN.txt"] {
        assert!(matches!(
            mgr.acquire(browser_req(reserved, "goal-1", "task-1", "worker-a"))
                .unwrap_err(),
            WorkspaceLeaseError::Invalid(_)
        ));
    }
}

#[test]
fn expired_lease_does_not_block_capacity_and_cannot_be_resumed() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::with_max_concurrent(dir.path().to_path_buf(), 1);

    let mut exp_req = browser_req("proj-1", "goal-1", "task-1", "worker-exp");
    exp_req.expires_at = format_unix(unix_now() - 5);
    let expired = mgr.acquire(exp_req).unwrap();
    let expired_profile = expired.profile_dir.clone().unwrap();
    assert!(expired_profile.is_dir());

    // Pausing and attempting to resume an expired lease must fail with LeaseExpired.
    mgr.pause_worker(&expired.workspace_id, "proj-1").unwrap();
    assert!(matches!(
        mgr.resume_worker(&expired.workspace_id, "proj-1", "pol-v2")
            .unwrap_err(),
        WorkspaceLeaseError::LeaseExpired { .. }
    ));

    // Acquiring a fresh lease sweeps the expired lease so capacity=1 is NOT wedged.
    let fresh = mgr
        .acquire(browser_req("proj-1", "goal-1", "task-2", "worker-fresh"))
        .unwrap();
    assert_eq!(fresh.state, WorkspaceLeaseState::Active);
    assert!(
        !expired_profile.exists(),
        "swept expired profile must be cleaned up"
    );
}

#[test]
fn generation_directories_are_isolated_across_release_and_reacquire_and_code_checkouts_do_not_overlap()
 {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());

    let mut req = browser_req("proj-1", "goal-1", "task-1", "worker-a");
    req.workspace_id = Some("ws-reused".into());
    let gen1 = mgr.acquire(req.clone()).unwrap();
    let p1 = gen1.profile_dir.clone().unwrap();
    assert!(
        p1.to_string_lossy()
            .contains(&format!("gen-{}", gen1.generation))
    );

    mgr.release(&gen1.workspace_id, "proj-1", "retry").unwrap();
    assert!(!p1.exists());

    req.attempt_number = 2;
    let gen2 = mgr.acquire(req).unwrap();
    let p2 = gen2.profile_dir.clone().unwrap();
    assert!(gen2.generation > gen1.generation);
    assert!(
        p2.to_string_lossy()
            .contains(&format!("gen-{}", gen2.generation))
    );
    assert_ne!(p1, p2);
    assert!(p2.is_dir());

    // Two concurrent live Code leases cannot share the same checkout path.
    let wt = dir.path().join("wt-shared");
    std::fs::create_dir_all(&wt).unwrap();
    let code_req = |worker: &str| AcquireWorkspaceLease {
        workspace_id: None,
        project_id: "proj-1".into(),
        goal_id: "goal-1".into(),
        task_id: format!("task-{worker}"),
        attempt_number: 1,
        worker_id: worker.into(),
        mode: SessionWorkspaceMode::Code,
        parent_cwd: Some(dir.path().join("main-repo")),
        checkout: Some(wt.clone()),
        preview_tab_id: None,
        expires_at: future_expiry(),
        policy_revision: "pol-v1".into(),
    };
    let _c1 = mgr.acquire(code_req("code-a")).unwrap();
    assert!(matches!(
        mgr.acquire(code_req("code-b")).unwrap_err(),
        WorkspaceLeaseError::SharedCheckoutForbidden
    ));
}
