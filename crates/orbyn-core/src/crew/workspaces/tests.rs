use orbyn_contracts::{
    CreateRoleGrantRequest, ProvisionRoleWorkspaceRequest, RoleGrantScope, RoleWorkspaceStatus,
    WorkspaceRole,
};

use super::takeover::{BrowserTakeoverCoordinator, TAKEOVER_SILENCE_TIMEOUT_MS};
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;

fn test_core() -> (Core, crate::testing::TempDir, String) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    let core = Core::open(cfg).unwrap();
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Workspaces", false);
    core.store.trust_project(&project.id, "test").unwrap();
    (core, dir, project.id)
}

#[test]
fn separate_buyer_and_backend_workspaces_have_distinct_browser_profiles() {
    let (core, _dir, project_id) = test_core();

    let buyer_qa = core
        .provision_role_workspace(
            &project_id,
            ProvisionRoleWorkspaceRequest {
                run_id: "run-qa-buyer".into(),
                role: WorkspaceRole::Qa,
                worktree_path: Some("/tmp/wt-buyer".into()),
            },
        )
        .unwrap();

    let admin_qa = core
        .provision_role_workspace(
            &project_id,
            ProvisionRoleWorkspaceRequest {
                run_id: "run-qa-admin".into(),
                role: WorkspaceRole::Backend,
                worktree_path: Some("/tmp/wt-admin".into()),
            },
        )
        .unwrap();

    assert!(buyer_qa.browser_profile_id.is_some());
    assert!(admin_qa.browser_profile_id.is_some());
    assert_ne!(buyer_qa.browser_profile_id, admin_qa.browser_profile_id);
    let buyer_dir = core
        .workspace_browser_profile_dir(&project_id, &buyer_qa.run_id, &buyer_qa.id)
        .unwrap();
    let admin_dir = core
        .workspace_browser_profile_dir(&project_id, &admin_qa.run_id, &admin_qa.id)
        .unwrap();
    assert_ne!(buyer_dir, admin_dir);
    assert!(buyer_dir.ends_with("browser-profile"));

    // Reviewer stays read-only with optional worktree_path and no browser profile.
    let reviewer = core
        .provision_role_workspace(
            &project_id,
            ProvisionRoleWorkspaceRequest {
                run_id: "run-review".into(),
                role: WorkspaceRole::Reviewer,
                worktree_path: None,
            },
        )
        .unwrap();
    assert!(reviewer.worktree_path.is_none());
    assert!(reviewer.browser_profile_id.is_none());
}

#[test]
fn role_grants_fail_closed_expire_revoke_and_deny_reviewer_write() {
    let (core, _dir, project_id) = test_core();

    // Unset grant => denied (fail closed).
    assert!(
        !core
            .check_role_app_access(
                &project_id,
                WorkspaceRole::Delivery,
                "vercel-preview",
                RoleGrantScope::DeployPreview,
                Some("2026-12-14T04:00:00Z"),
            )
            .unwrap()
    );

    // Reviewer is ALWAYS denied write and deploy_preview.
    assert!(
        core.grant_role_app_access(
            &project_id,
            CreateRoleGrantRequest {
                role: WorkspaceRole::Reviewer,
                app_id: "github".into(),
                scope: RoleGrantScope::Write,
                ttl_secs: 300,
            },
            "person",
            Some("2026-12-14T04:00:00Z"),
        )
        .is_err()
    );
    assert!(
        !core
            .check_role_app_access(
                &project_id,
                WorkspaceRole::Reviewer,
                "github",
                RoleGrantScope::Write,
                Some("2026-12-14T04:00:00Z"),
            )
            .unwrap()
    );

    // Grant Delivery explicit DeployPreview for 60s.
    let grant = core
        .grant_role_app_access(
            &project_id,
            CreateRoleGrantRequest {
                role: WorkspaceRole::Delivery,
                app_id: "vercel-preview".into(),
                scope: RoleGrantScope::DeployPreview,
                ttl_secs: 60,
            },
            "person",
            Some("2026-12-14T04:00:00Z"),
        )
        .unwrap();

    // Allowed while active.
    assert!(
        core.check_role_app_access(
            &project_id,
            WorkspaceRole::Delivery,
            "vercel-preview",
            RoleGrantScope::DeployPreview,
            Some("2026-12-14T04:00:30Z"),
        )
        .unwrap()
    );

    // Denied automatically once expired.
    assert!(
        !core
            .check_role_app_access(
                &project_id,
                WorkspaceRole::Delivery,
                "vercel-preview",
                RoleGrantScope::DeployPreview,
                Some("2026-12-14T04:01:00Z"),
            )
            .unwrap()
    );

    // Revoking immediately denies even before expiry.
    let _ = core.revoke_role_grant(&project_id, &grant.id).unwrap();
    assert!(
        !core
            .check_role_app_access(
                &project_id,
                WorkspaceRole::Delivery,
                "vercel-preview",
                RoleGrantScope::DeployPreview,
                Some("2026-12-14T04:00:10Z"),
            )
            .unwrap()
    );

    // Teardown with revoke_grants=true revokes ONLY (project_id, existing.role) grants,
    // leaving concurrent grants for other roles intact.
    let ws = core
        .provision_role_workspace(
            &project_id,
            ProvisionRoleWorkspaceRequest {
                run_id: "run-cancel".into(),
                role: WorkspaceRole::Frontend,
                worktree_path: None,
            },
        )
        .unwrap();
    let _frontend_grant = core
        .grant_role_app_access(
            &project_id,
            CreateRoleGrantRequest {
                role: WorkspaceRole::Frontend,
                app_id: "figma".into(),
                scope: RoleGrantScope::Read,
                ttl_secs: 600,
            },
            "person",
            Some("2026-12-14T04:00:00Z"),
        )
        .unwrap();
    let _backend_grant = core
        .grant_role_app_access(
            &project_id,
            CreateRoleGrantRequest {
                role: WorkspaceRole::Backend,
                app_id: "postgres-dev".into(),
                scope: RoleGrantScope::Write,
                ttl_secs: 600,
            },
            "person",
            Some("2026-12-14T04:00:00Z"),
        )
        .unwrap();
    let profile_dir = core
        .workspace_browser_profile_dir(&project_id, &ws.run_id, &ws.id)
        .unwrap();
    std::fs::create_dir_all(&profile_dir).unwrap();
    std::fs::write(profile_dir.join("cookie"), "x").unwrap();
    let torn = core
        .teardown_role_workspace(&project_id, &ws.id, true)
        .unwrap();
    assert_eq!(torn.status, RoleWorkspaceStatus::TornDown);
    assert!(
        !profile_dir.exists(),
        "teardown removes the isolated browser profile"
    );
    assert!(
        !core
            .check_role_app_access(
                &project_id,
                WorkspaceRole::Frontend,
                "figma",
                RoleGrantScope::Read,
                Some("2026-12-14T04:00:10Z"),
            )
            .unwrap()
    );
    assert!(
        core.check_role_app_access(
            &project_id,
            WorkspaceRole::Backend,
            "postgres-dev",
            RoleGrantScope::Write,
            Some("2026-12-14T04:00:10Z"),
        )
        .unwrap()
    );
    // Torn-down workspace refuses takeover.
    assert!(
        core.crew_take_workspace_control(&project_id, &ws.id, "viewer-alice")
            .is_err()
    );
}

#[test]
fn workspace_rejects_path_traversal_and_reconciles_stale_takeover_status() {
    let (core, _dir, project_id) = test_core();

    for bad_run_id in ["../escape", "/abs/path", "nested/run", "..", "a\\b"] {
        let err = core
            .provision_role_workspace(
                &project_id,
                ProvisionRoleWorkspaceRequest {
                    run_id: bad_run_id.into(),
                    role: WorkspaceRole::Qa,
                    worktree_path: None,
                },
            )
            .unwrap_err();
        assert!(
            matches!(err, crate::error::CoreError::Invalid(_)),
            "expected Invalid for run_id={bad_run_id:?}, got {err:?}"
        );
    }

    // Reconcile DB paused_for_takeover back to active when in-memory takeover is gone
    // (simulating 65s dead-man's switch expiry or process restart).
    let ws = core
        .provision_role_workspace(
            &project_id,
            ProvisionRoleWorkspaceRequest {
                run_id: "run-reconcile".into(),
                role: WorkspaceRole::Qa,
                worktree_path: None,
            },
        )
        .unwrap();
    let _ = core
        .crew_take_workspace_control(&project_id, &ws.id, "viewer-alice")
        .unwrap();
    // Simulate process restart / dead-man's switch clearing in-memory takeover.
    core.crew.takeovers.remove_workspace(&ws.id);

    let state = core.crew_workspaces_state(&project_id).unwrap();
    let refreshed = state
        .workspaces
        .iter()
        .find(|w| w.id == ws.id)
        .expect("workspace present");
    assert_eq!(refreshed.status, RoleWorkspaceStatus::Active);
}

#[test]
fn browser_takeover_epoch_pause_65s_dead_man_switch_and_secret_guard() {
    let coord = BrowserTakeoverCoordinator::new();
    let ws = "ws-browser-1";

    assert_eq!(coord.can_automate(ws, 1_000), Ok(0));

    // Human takes control -> epoch increments, automation blocked, lease_id not in public status.
    let (status, lease_id) = coord.take_control(ws, "viewer-alice", 1_000);
    assert!(status.active);
    assert_eq!(status.epoch, 1);
    assert_eq!(status.viewer_id.as_deref(), Some("viewer-alice"));
    assert_eq!(coord.can_automate(ws, 5_000), Err("human_takeover_active"));

    // Heartbeat keeps lease alive.
    let hb = coord.heartbeat(ws, &lease_id, 40_000).unwrap();
    assert_eq!(hb.last_heartbeat_ms, Some(40_000));
    assert_eq!(coord.can_automate(ws, 90_000), Err("human_takeover_active"));

    // After 65s silence from last heartbeat (40_000 + 65_000 = 105_000), dead-man's switch releases.
    let released = coord.sweep_silent(40_000 + TAKEOVER_SILENCE_TIMEOUT_MS);
    assert_eq!(released, vec![ws.to_owned()]);
    assert_eq!(
        coord.can_automate(ws, 40_000 + TAKEOVER_SILENCE_TIMEOUT_MS),
        Ok(2)
    );

    // SecretGuard blocks eval/screenshots while password is in DOM, clears on navigate.
    assert_eq!(coord.can_eval_or_screenshot(ws), Ok(()));
    coord.mark_secret_in_dom(ws);
    assert_eq!(coord.can_eval_or_screenshot(ws), Err("secret_in_dom"));
    assert!(coord.status(ws, 200_000).secret_in_dom);

    coord.clear_secret_on_navigate(ws);
    assert_eq!(coord.can_eval_or_screenshot(ws), Ok(()));
    assert!(!coord.status(ws, 200_000).secret_in_dom);
}

#[test]
fn channel_browser_requires_live_host_binding_and_fences_takeover_and_revocation() {
    use crate::crew::channel_runner::ActiveChannelBotRun;
    use orbyn_contracts::{CrewBotRole, DelegationOrigin};
    use std::sync::Arc;

    let (core, _dir, project) = test_core();
    let core = Arc::new(core);
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .active_by_child
        .insert(
            "child".into(),
            ActiveChannelBotRun {
                parent_thread_id: "chief".into(),
                project_id: project.clone(),
                bot_id: "tester".into(),
                bot_name: "Tester".into(),
                role: CrewBotRole::Tester,
                worktree_isolated: true,
                task_id: "task".into(),
                depth: 0,
                origin: DelegationOrigin::ChiefOfStaff,
                batch_run_id: None,
                caller_thread_id: None,
                worktree: Some("/tmp/qa".into()),
                owned_paths: Vec::new(),
                engine: "claude".into(),
                reports_subagents: false,
                native_subagents: Default::default(),
                waiting_approval: false,
                turn_budget: 10,
                execution_policy: Default::default(),
                turns_used: 0,
                step_count: 0,
                turn_budget_hit: false,
            },
        );
    let permit = || core.crew_workspace_permit(&project, "child", "turn", "orbyn_preview_open");
    assert!(permit().is_err());
    assert!(
        core.bind_channel_workspace("other", "child", "turn")
            .is_err()
    );
    let guard = core
        .bind_channel_workspace(&project, "child", "turn")
        .unwrap()
        .unwrap();
    let ws = core
        .crew_workspaces_state(&project)
        .unwrap()
        .workspaces
        .remove(0);
    assert_eq!(ws.role, WorkspaceRole::Qa);
    assert_eq!(ws.worktree_path.as_deref(), Some("/tmp/qa"));
    assert!(permit().is_err());
    let grant = core
        .grant_role_app_access(
            &project,
            CreateRoleGrantRequest {
                role: WorkspaceRole::Qa,
                app_id: "browser".into(),
                scope: RoleGrantScope::Write,
                ttl_secs: 300,
            },
            "person",
            None,
        )
        .unwrap();
    assert!(
        core.crew_workspace_permit(&project, "other", "turn", "orbyn_preview_open")
            .is_err()
    );
    assert!(
        core.crew_workspace_permit(&project, "child", "turn", "orbyn_issue_read")
            .is_err()
    );
    core.grant_role_app_access(
        &project,
        CreateRoleGrantRequest {
            role: WorkspaceRole::Qa,
            app_id: "github".into(),
            scope: RoleGrantScope::Read,
            ttl_secs: 300,
        },
        "person",
        None,
    )
    .unwrap();
    assert!(
        core.crew_workspace_permit(&project, "child", "turn", "orbyn_issue_read")
            .unwrap()
            .is_some()
    );
    assert!(
        core.crew_workspace_permit(&project, "child", "turn", "orbyn_issue_create")
            .is_err()
    );
    let before = permit().unwrap().unwrap();
    assert_eq!(before.workspace_id(), ws.id);
    assert!(before.browser_profile_dir().is_some());
    core.crew.takeovers.mark_secret_in_dom(&ws.id);
    assert!(
        before.recheck(&core).is_err(),
        "SecretGuard blocks preview operations"
    );
    core.crew.takeovers.clear_secret_on_navigate(&ws.id);
    before.register(&core, "owned").unwrap();
    assert!(before.owns(&core, "owned"));
    assert!(!before.owns(&core, "unrelated"));
    let lease = core
        .crew_take_workspace_control(&project, &ws.id, "viewer")
        .unwrap();
    assert!(permit().is_err());
    let heartbeat = core
        .crew_heartbeat_workspace_control(&project, &ws.id, &lease.lease_id)
        .unwrap();
    assert!(heartbeat.active);
    assert!(heartbeat.last_heartbeat_ms.is_some());
    assert!(
        core.crew_heartbeat_workspace_control(&project, &ws.id, "wrong-lease")
            .is_err()
    );
    core.crew_release_workspace_control(&project, &ws.id, Some(&lease.lease_id))
        .unwrap();
    assert!(before.recheck(&core).is_err());
    let after = permit().unwrap().unwrap();
    assert!(!after.owns(&core, "owned"));
    core.revoke_role_grant(&project, &grant.id).unwrap();
    assert!(after.recheck(&core).is_err());
    drop(guard);
    assert!(permit().is_err());
    assert_eq!(
        core.store
            .get_role_workspace(&project, &ws.id)
            .unwrap()
            .status,
        RoleWorkspaceStatus::TornDown
    );
}

#[test]
fn role_grants_persist_active_and_keep_expired_and_revoked_denied_across_restart() {
    let (core, dir, project_id) = test_core();
    let grant = |role, app: &str, scope, ttl_secs| {
        core.grant_role_app_access(
            &project_id,
            CreateRoleGrantRequest {
                role,
                app_id: app.into(),
                scope,
                ttl_secs,
            },
            "person",
            Some("2026-12-14T04:00:00Z"),
        )
        .unwrap()
    };

    let _active = grant(
        WorkspaceRole::Delivery,
        "vercel-preview",
        RoleGrantScope::DeployPreview,
        600,
    );
    let _expiring = grant(WorkspaceRole::Frontend, "figma", RoleGrantScope::Read, 60);
    let revoked = grant(WorkspaceRole::Backend, "github", RoleGrantScope::Write, 600);
    core.revoke_role_grant(&project_id, &revoked.id).unwrap();
    drop(core);

    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    let reopened = Core::open(cfg).unwrap();
    let allowed = |role, app, scope, at| {
        reopened
            .check_role_app_access(&project_id, role, app, scope, Some(at))
            .unwrap()
    };

    assert!(allowed(
        WorkspaceRole::Delivery,
        "vercel-preview",
        RoleGrantScope::DeployPreview,
        "2026-12-14T04:05:00Z"
    ));
    assert!(!allowed(
        WorkspaceRole::Frontend,
        "figma",
        RoleGrantScope::Read,
        "2026-12-14T04:05:00Z"
    ));
    assert!(!allowed(
        WorkspaceRole::Backend,
        "github",
        RoleGrantScope::Write,
        "2026-12-14T04:00:10Z"
    ));
}
