//! Deterministic Rust Cross-Layer Pilot Qualification Checks (#4438 / A06).
//!
//! Exercises `WorkerWorkspaceLeaseManager` (#4436), `FrameEpochGuard` + `worker_privacy`
//! (#4437), and `Core::open` persisted takeover reconciliation without sleeps, network
//! dependencies, or real Chromium processes.

use orbyn_contracts::{
    PointerKind, PointerPhase, ProvisionRoleWorkspaceRequest, RoleWorkspaceStatus,
    SessionWorkspaceMode, WorkerPointerEvent, WorkerPreviewFrameMeta, WorkspaceRole,
};

use super::lease_manager::{
    AcquireWorkspaceLease, WorkerWorkspaceLease, WorkerWorkspaceLeaseManager, WorkspaceCapability,
    WorkspaceLeaseError, WorkspaceLeaseState,
};
use crate::app::{Core, CoreConfig};
use crate::browser::preview::worker_stream::{
    FrameEpochGuard, PrivacyDecision, build_worker_frame, classify_private_surface,
    ensure_preview_input_allowed, pointer_kind_for_workspace,
};
use crate::crew::fixtures;
use crate::util::{format_unix, unix_now};

const BASE_TIME_MS: u64 = 1_760_000_000_000;
const PROJECT_ID: &str = "proj-pilot";
const GOAL_ID: &str = "goal-4438";

fn future_expiry() -> String {
    format_unix(unix_now() + 3600)
}

fn browser_req(worker: &str, tab: &str, workspace_id: Option<&str>) -> AcquireWorkspaceLease {
    AcquireWorkspaceLease {
        workspace_id: workspace_id.map(str::to_owned),
        project_id: PROJECT_ID.into(),
        goal_id: GOAL_ID.into(),
        task_id: format!("task-{worker}"),
        attempt_number: 1,
        worker_id: worker.into(),
        mode: SessionWorkspaceMode::Browser,
        parent_cwd: None,
        checkout: None,
        preview_tab_id: Some(tab.into()),
        expires_at: future_expiry(),
        policy_revision: "pol-pilot-v1".into(),
    }
}

fn frame_meta(ws: &str, generation: u64, surface: &str, sequence: u64) -> WorkerPreviewFrameMeta {
    WorkerPreviewFrameMeta {
        workspace_id: ws.into(),
        generation,
        surface_id: surface.into(),
        viewport_epoch: 1,
        sequence,
        captured_at_ms: BASE_TIME_MS + sequence * 100,
        width: 1280,
        height: 800,
        scroll_x: 0.0,
        scroll_y: 0.0,
        scale: 1.0,
        redacted: false,
        redact_reason: None,
    }
}

fn verified_pointer(
    ws: &str,
    generation: u64,
    surface: &str,
    worker_id: &str,
    worker_name: &str,
    sequence: u64,
) -> WorkerPointerEvent {
    WorkerPointerEvent {
        workspace_id: ws.into(),
        generation,
        surface_id: surface.into(),
        viewport_epoch: 1,
        sequence,
        captured_at_ms: BASE_TIME_MS + sequence * 100,
        x: 640.0,
        y: 360.0,
        width: 1280,
        height: 800,
        scale: 1.0,
        worker_id: worker_id.into(),
        worker_name: worker_name.into(),
        kind: PointerKind::ActionMarker,
        phase: PointerPhase::Click,
        acknowledged: true,
        action_label: Some("Click Run Check".into()),
    }
}

fn auth(
    mgr: &WorkerWorkspaceLeaseManager,
    lease: &WorkerWorkspaceLease,
    project: &str,
    generation: u64,
    cap: WorkspaceCapability,
    now: i64,
) -> Result<WorkerWorkspaceLease, WorkspaceLeaseError> {
    mgr.authorize_dispatch(&lease.workspace_id, project, generation, cap, now)
}

#[test]
fn scenario_1_code_and_two_same_origin_browser_workspaces_are_strictly_isolated() {
    let dir = crate::testing::TempDir::new();
    let parent_checkout = dir.path().join("repo-parent");
    let code_worktree = dir.path().join("wt-code-worker");
    std::fs::create_dir_all(&parent_checkout).unwrap();
    std::fs::create_dir_all(&code_worktree).unwrap();

    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());
    let code = mgr
        .acquire(AcquireWorkspaceLease {
            workspace_id: None,
            project_id: PROJECT_ID.into(),
            goal_id: GOAL_ID.into(),
            task_id: "task-code".into(),
            attempt_number: 1,
            worker_id: "worker-code".into(),
            mode: SessionWorkspaceMode::Code,
            parent_cwd: Some(parent_checkout),
            checkout: Some(code_worktree),
            preview_tab_id: None,
            expires_at: future_expiry(),
            policy_revision: "pol-pilot-v1".into(),
        })
        .unwrap();
    let a = mgr
        .acquire(browser_req("worker-browser-a", "tab-same-origin-a", None))
        .unwrap();
    let b = mgr
        .acquire(browser_req("worker-browser-b", "tab-same-origin-b", None))
        .unwrap();

    // Distinct workspace IDs, monotonic generations, and isolated storage/cookie roots.
    assert_ne!(code.workspace_id, a.workspace_id);
    assert_ne!(a.workspace_id, b.workspace_id);
    assert!(code.generation < a.generation && a.generation < b.generation);
    assert!(code.profile_dir.is_none());

    let profile_a = a.profile_dir.as_ref().expect("browser_a profile");
    let profile_b = b.profile_dir.as_ref().expect("browser_b profile");
    assert_ne!(profile_a, profile_b);
    assert!(!profile_a.starts_with(profile_b) && !profile_b.starts_with(profile_a));

    // Write distinct same-origin session cookies and storage files into each profile dir.
    let cookie_a = profile_a.join("Cookies");
    let cookie_b = profile_b.join("Cookies");
    std::fs::write(&cookie_a, "session=worker-a-token; Domain=app.example.com").unwrap();
    std::fs::write(&cookie_b, "session=worker-b-token; Domain=app.example.com").unwrap();
    std::fs::write(profile_a.join("origin-a-only.json"), r#"{"worker":"a"}"#).unwrap();
    assert_eq!(
        std::fs::read_to_string(&cookie_a).unwrap(),
        "session=worker-a-token; Domain=app.example.com"
    );
    assert_eq!(
        std::fs::read_to_string(&cookie_b).unwrap(),
        "session=worker-b-token; Domain=app.example.com"
    );
    assert!(!profile_b.join("origin-a-only.json").exists());

    // FrameEpochGuard accepts own worker frames + verified pointers and rejects cross-worker data.
    let mut guard_a = FrameEpochGuard::new(&a.workspace_id, a.generation, "tab-same-origin-a", 1);
    let mut guard_b = FrameEpochGuard::new(&b.workspace_id, b.generation, "tab-same-origin-b", 1);
    let meta_a = frame_meta(&a.workspace_id, a.generation, "tab-same-origin-a", 1);
    let meta_b = frame_meta(&b.workspace_id, b.generation, "tab-same-origin-b", 1);
    let ptr_a = verified_pointer(
        &a.workspace_id,
        a.generation,
        "tab-same-origin-a",
        "worker-browser-a",
        "Browser Alpha",
        1,
    );
    let ptr_b = verified_pointer(
        &b.workspace_id,
        b.generation,
        "tab-same-origin-b",
        "worker-browser-b",
        "Browser Beta",
        1,
    );

    assert!(guard_a.accept_frame(&meta_a));
    assert!(guard_a.accept_pointer(&ptr_a, false));
    assert!(guard_b.accept_frame(&meta_b));
    assert!(guard_b.accept_pointer(&ptr_b, false));

    let cross_meta_b = frame_meta(&b.workspace_id, b.generation, "tab-same-origin-b", 2);
    let cross_ptr_b = verified_pointer(
        &b.workspace_id,
        b.generation,
        "tab-same-origin-b",
        "worker-browser-b",
        "Browser Beta",
        2,
    );
    assert!(!guard_a.accept_frame(&cross_meta_b));
    assert!(!guard_a.accept_pointer(&cross_ptr_b, false));
    assert!(!guard_b.accept_frame(&meta_a));
    assert!(!guard_b.accept_pointer(&ptr_a, false));

    // Single-field mismatches (workspace_id only, generation only, surface_id only) must fail.
    for (ws, generation, surface, seq) in [
        (&b.workspace_id, a.generation, "tab-same-origin-a", 3),
        (&a.workspace_id, b.generation, "tab-same-origin-a", 4),
        (&a.workspace_id, a.generation, "tab-same-origin-b", 5),
    ] {
        assert!(!guard_a.accept_frame(&frame_meta(ws, generation, surface, seq)));
        assert!(!guard_a.accept_pointer(
            &verified_pointer(
                ws,
                generation,
                surface,
                "worker-browser-a",
                "Browser Alpha",
                seq
            ),
            false,
        ));
    }

    // Code worker never emits a cursor and rejects visual preview pointer input.
    assert_eq!(pointer_kind_for_workspace(SessionWorkspaceMode::Code), None);
    assert_eq!(
        pointer_kind_for_workspace(SessionWorkspaceMode::Browser),
        Some(PointerKind::ActionMarker)
    );
    assert!(ensure_preview_input_allowed(SessionWorkspaceMode::Code).is_err());
    assert!(ensure_preview_input_allowed(SessionWorkspaceMode::Browser).is_ok());
}

#[test]
fn scenario_2_pause_and_release_worker_a_while_worker_b_continues_uninterrupted() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());
    let now = unix_now();
    let a = mgr.acquire(browser_req("worker-a", "tab-a", None)).unwrap();
    let b = mgr.acquire(browser_req("worker-b", "tab-b", None)).unwrap();
    let mut guard_a = FrameEpochGuard::new(&a.workspace_id, a.generation, "tab-a", 1);
    let mut guard_b = FrameEpochGuard::new(&b.workspace_id, b.generation, "tab-b", 1);
    assert!(guard_a.accept_frame(&frame_meta(&a.workspace_id, a.generation, "tab-a", 1)));

    // Pause Worker A: Act denied, View allowed; Worker B continues uninterrupted.
    let paused_a = mgr.pause_worker(&a.workspace_id, PROJECT_ID).unwrap();
    assert_eq!(paused_a.state, WorkspaceLeaseState::Paused);
    assert!(matches!(
        auth(
            &mgr,
            &a,
            PROJECT_ID,
            a.generation,
            WorkspaceCapability::Act,
            now
        ),
        Err(WorkspaceLeaseError::CapabilityDenied { .. })
    ));
    assert!(
        auth(
            &mgr,
            &a,
            PROJECT_ID,
            a.generation,
            WorkspaceCapability::View,
            now
        )
        .is_ok()
    );
    assert!(
        auth(
            &mgr,
            &b,
            PROJECT_ID,
            b.generation,
            WorkspaceCapability::Act,
            now
        )
        .is_ok()
    );
    assert!(guard_b.accept_frame(&frame_meta(&b.workspace_id, b.generation, "tab-b", 1)));
    assert!(guard_b.accept_pointer(
        &verified_pointer(
            &b.workspace_id,
            b.generation,
            "tab-b",
            "worker-b",
            "Browser Beta",
            1
        ),
        false
    ));

    // Resume Worker A bumps generation and fences stale pre-pause generation.
    let resumed_a = mgr
        .resume_worker(&a.workspace_id, PROJECT_ID, "pol-pilot-v2")
        .unwrap();
    assert!(resumed_a.generation > a.generation);
    assert!(matches!(
        auth(&mgr, &a, PROJECT_ID, a.generation, WorkspaceCapability::Act, now),
        Err(WorkspaceLeaseError::StaleGeneration { expected, actual })
            if expected == resumed_a.generation && actual == a.generation
    ));
    assert!(guard_a.rebind_lease(&resumed_a.workspace_id, resumed_a.generation, "tab-a", 1));
    assert!(!guard_a.rebind_lease(&a.workspace_id, a.generation, "tab-a", 1));
    assert!(!guard_a.accept_frame(&frame_meta(&a.workspace_id, a.generation, "tab-a", 2)));
    assert!(guard_a.accept_frame(&frame_meta(
        &resumed_a.workspace_id,
        resumed_a.generation,
        "tab-a",
        1
    )));

    // Release Worker A: cleans up A's profile and rejects dispatch while B keeps running.
    let receipt = mgr
        .release(&a.workspace_id, PROJECT_ID, "operator_stopped")
        .unwrap();
    assert!(receipt.cleaned_profile);
    assert!(!a.profile_dir.as_ref().unwrap().exists());
    assert!(matches!(
        auth(
            &mgr,
            &a,
            PROJECT_ID,
            resumed_a.generation,
            WorkspaceCapability::Act,
            now
        ),
        Err(WorkspaceLeaseError::LeaseInactive {
            state: WorkspaceLeaseState::Released,
            ..
        })
    ));

    assert!(b.profile_dir.as_ref().unwrap().exists());
    assert!(
        auth(
            &mgr,
            &b,
            PROJECT_ID,
            b.generation,
            WorkspaceCapability::Act,
            now
        )
        .is_ok()
    );
    assert!(guard_b.accept_frame(&frame_meta(&b.workspace_id, b.generation, "tab-b", 2)));
    assert!(guard_b.accept_pointer(
        &verified_pointer(
            &b.workspace_id,
            b.generation,
            "tab-b",
            "worker-b",
            "Browser Beta",
            2
        ),
        false
    ));
}

#[test]
fn scenario_3_crash_and_restart_reconciliation_without_duplicate_workspaces() {
    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());
    let now = unix_now();
    let a = mgr
        .acquire(browser_req("worker-a", "tab-a", Some("ws-reconcile-a")))
        .unwrap();
    let b = mgr
        .acquire(browser_req("worker-b", "tab-b", Some("ws-reconcile-b")))
        .unwrap();

    // Wrong-project access is strictly rejected.
    assert!(matches!(
        auth(
            &mgr,
            &a,
            "proj-other",
            a.generation,
            WorkspaceCapability::Act,
            now
        ),
        Err(WorkspaceLeaseError::ProjectMismatch { .. })
    ));

    // Crash-reconcile Worker A once; second reconcile is a no-op with zero duplicate receipts.
    let receipts = mgr.crash_reconcile(PROJECT_ID, "worker-a");
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].workspace_id, "ws-reconcile-a");
    assert!(receipts[0].cleaned_profile);
    assert!(mgr.crash_reconcile(PROJECT_ID, "worker-a").is_empty());
    assert!(
        mgr.active_for_worker(PROJECT_ID, GOAL_ID, None, "worker-b")
            .is_some()
    );

    // Re-acquiring Worker A bumps generation, rejects stale generation, and yields one active lease.
    let recovered_a = mgr
        .acquire(browser_req("worker-a", "tab-a-2", Some("ws-reconcile-a")))
        .unwrap();
    assert!(recovered_a.generation > a.generation);
    assert!(matches!(
        auth(
            &mgr,
            &recovered_a,
            PROJECT_ID,
            a.generation,
            WorkspaceCapability::Act,
            now
        ),
        Err(WorkspaceLeaseError::StaleGeneration { .. })
    ));
    let active_a = mgr
        .active_for_worker(PROJECT_ID, GOAL_ID, None, "worker-a")
        .expect("single active lease for recovered worker-a");
    assert_eq!(active_a.generation, recovered_a.generation);

    // Live re-query confirms Worker B stayed active and authorized after Worker A recovery.
    let live_b = mgr
        .active_for_worker(PROJECT_ID, GOAL_ID, None, "worker-b")
        .expect("worker-b must remain active after worker-a recovery");
    assert_eq!(live_b.workspace_id, b.workspace_id);
    assert_eq!(live_b.generation, b.generation);
    let live_b_lease = mgr
        .authorize_dispatch(
            &live_b.workspace_id,
            PROJECT_ID,
            live_b.generation,
            WorkspaceCapability::Act,
            now,
        )
        .expect("worker-b must still authorize Act");
    assert_eq!(live_b_lease.state, WorkspaceLeaseState::Active);

    // Persisted Core restart reconciliation: paused_for_takeover recovers once with zero duplicates.
    let core_dir = crate::testing::TempDir::new();
    let repo_dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(core_dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;

    let (project_id, workspace_id) = {
        let core = Core::open(cfg.clone()).unwrap();
        let project = fixtures::project(
            &core,
            &repo_dir.path().to_string_lossy(),
            "Pilot Repo",
            false,
        );
        core.store.trust_project(&project.id, "test").unwrap();
        let ws = core
            .provision_role_workspace(
                &project.id,
                ProvisionRoleWorkspaceRequest {
                    run_id: "run-4438".into(),
                    role: WorkspaceRole::Qa,
                    worktree_path: None,
                },
            )
            .unwrap();
        core.crew_take_workspace_control(&project.id, &ws.id, "viewer-1")
            .unwrap();
        (project.id, ws.id)
    };

    let restarted = Core::open(cfg).unwrap();
    let state = restarted.crew_workspaces_state(&project_id).unwrap();
    assert_eq!(state.workspaces.len(), 1);
    assert_eq!(state.workspaces[0].id, workspace_id);
    assert_eq!(state.workspaces[0].status, RoleWorkspaceStatus::Active);
}

#[test]
fn scenario_4_privacy_gate_personal_desktop_boundary_and_teardown_cleanup() {
    let private_cases = [
        (
            "https://accounts.google.com/v3/signin",
            "Sign in - Google Accounts",
            false,
        ),
        ("https://app.example.com/login", "App Login", false),
        ("file:///Users/demo/.ssh/id_rsa", "id_rsa", false),
        (
            "https://staging.example.com/settings",
            "Workspace Settings",
            true,
        ),
    ];

    // Positive control: normal non-sensitive origin passes privacy gate and preserves pixels.
    let allow = classify_private_surface("https://app.example.com/dashboard", "Dashboard", false);
    assert_eq!(allow, PrivacyDecision::Allow);
    let clean = build_worker_frame(
        frame_meta("ws-privacy", 1, "tab-privacy", 1),
        Some("CLEAN_JPEG_BASE64".into()),
        allow,
    );
    assert_eq!(clean.jpeg_base64.as_deref(), Some("CLEAN_JPEG_BASE64"));
    assert!(!clean.meta.redacted);
    assert!(clean.meta.redact_reason.is_none());

    let mut guard = FrameEpochGuard::new("ws-privacy", 1, "tab-privacy", 1);
    for (idx, (url, title, has_password_focus)) in private_cases.into_iter().enumerate() {
        let decision = classify_private_surface(url, title, has_password_focus);
        assert!(decision.is_suppressed(), "expected suppression for {url}");
        let seq = (idx as u64) + 2;
        let meta = frame_meta("ws-privacy", 1, "tab-privacy", seq);
        let frame = build_worker_frame(meta, Some("RAW_SECRET_PIXELS_BASE64".into()), decision);
        assert!(frame.jpeg_base64.is_none());
        assert!(frame.meta.redacted);
        assert!(frame.meta.redact_reason.is_some());

        let ptr = verified_pointer(
            "ws-privacy",
            1,
            "tab-privacy",
            "worker-a",
            "Browser Alpha",
            seq,
        );
        assert!(!guard.accept_pointer(&ptr, frame.meta.redacted));
        // Positive control: the exact same verified pointer is accepted once not redacted.
        assert!(guard.accept_pointer(&ptr, false));
    }

    // Personal desktop boundary: preview input forbidden, pointer kind None, lease forbidden.
    assert!(ensure_preview_input_allowed(SessionWorkspaceMode::Personal).is_err());
    assert_eq!(
        pointer_kind_for_workspace(SessionWorkspaceMode::Personal),
        None
    );

    let dir = crate::testing::TempDir::new();
    let mgr = WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf());
    let personal_err = mgr
        .acquire(AcquireWorkspaceLease {
            workspace_id: None,
            project_id: PROJECT_ID.into(),
            goal_id: GOAL_ID.into(),
            task_id: "task-personal".into(),
            attempt_number: 1,
            worker_id: "worker-personal".into(),
            mode: SessionWorkspaceMode::Personal,
            parent_cwd: None,
            checkout: None,
            preview_tab_id: None,
            expires_at: future_expiry(),
            policy_revision: "pol-pilot-v1".into(),
        })
        .unwrap_err();
    assert!(matches!(
        personal_err,
        WorkspaceLeaseError::PersonalDesktopForbidden
    ));

    // Teardown releases all leases and deletes both ephemeral profile_dirs on disk.
    let a = mgr
        .acquire(browser_req("worker-teardown-a", "tab-ta", None))
        .unwrap();
    let b = mgr
        .acquire(browser_req("worker-teardown-b", "tab-tb", None))
        .unwrap();
    let (profile_a, profile_b) = (
        a.profile_dir.clone().unwrap(),
        b.profile_dir.clone().unwrap(),
    );
    let (dl_a, dl_b) = (
        a.downloads_dir.clone().unwrap(),
        b.downloads_dir.clone().unwrap(),
    );
    std::fs::write(profile_a.join("Cookies"), "secret-a").unwrap();
    std::fs::write(profile_b.join("Cookies"), "secret-b").unwrap();

    assert!(
        mgr.release(&a.workspace_id, PROJECT_ID, "teardown")
            .unwrap()
            .cleaned_profile
    );
    assert!(
        mgr.release(&b.workspace_id, PROJECT_ID, "teardown")
            .unwrap()
            .cleaned_profile
    );
    assert!(!profile_a.exists() && !profile_b.exists());
    assert!(!dl_a.exists() && !dl_b.exists());
    assert!(
        mgr.active_for_worker(PROJECT_ID, GOAL_ID, None, "worker-teardown-a")
            .is_none()
    );
    assert!(
        mgr.active_for_worker(PROJECT_ID, GOAL_ID, None, "worker-teardown-b")
            .is_none()
    );
}
