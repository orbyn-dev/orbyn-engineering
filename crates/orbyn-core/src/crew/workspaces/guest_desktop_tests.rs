//! Deterministic Two-Guest Desktop Challenge, Platform Gating & Concurrency Tests (#4447 / C02).

use std::path::PathBuf;
use std::sync::{Arc, Barrier};

use orbyn_contracts::{PointerKind, SessionWorkspaceMode, WorkerPointerEvent};

use super::guest_coordinator::{AllocateGuestRequest, GuestControlError, GuestDesktopCoordinator};
use super::guest_desktop::test_backend::InMemoryGuestDesktopBackend;
use super::guest_desktop::{
    GuestDesktopBackend, GuestDesktopError, GuestDesktopHandle, GuestDesktopPlatformSupport,
    GuestDesktopSpec, GuestFrameSnapshot, GuestInputAction, GuestResourceLimits,
    HostGuestDesktopBackend, HostGuestDesktopProbe,
};
use super::lease_manager::{WorkerWorkspaceLeaseManager, WorkspaceCapability, WorkspaceLeaseError};
use super::takeover::BrowserTakeoverCoordinator;
use crate::browser::preview::worker_stream::{
    ensure_preview_input_allowed, pointer_kind_for_workspace,
};
use crate::util::{format_unix, unix_now};

const PROJECT_A: &str = "proj-pilot-4447";
const PROJECT_B: &str = "proj-other-tenant";

fn now_ms() -> u64 {
    u64::try_from(unix_now()).unwrap_or(0) * 1000
}

fn guest_req(
    worker_id: &str,
    worker_name: &str,
    mode: SessionWorkspaceMode,
) -> AllocateGuestRequest {
    AllocateGuestRequest {
        project_id: PROJECT_A.into(),
        goal_id: "goal-4447".into(),
        task_id: format!("task-{worker_id}"),
        attempt_number: 1,
        worker_id: worker_id.into(),
        worker_name: worker_name.into(),
        mode,
        expires_at: format_unix(unix_now() + 3600),
        policy_revision: "pol-v1".into(),
        limits: GuestResourceLimits::default(),
        display_width: 1440,
        display_height: 900,
    }
}

fn alloc<B: GuestDesktopBackend>(
    coord: &GuestDesktopCoordinator<B>,
    id: &str,
    name: &str,
) -> super::guest_coordinator::GuestAllocation {
    coord
        .allocate_guest(guest_req(id, name, SessionWorkspaceMode::GuestDesktop))
        .unwrap()
}

fn assert_lease_inactive(
    leases: &WorkerWorkspaceLeaseManager,
    ws: &str,
    generation: u64,
    now_s: i64,
) {
    assert!(matches!(
        leases.authorize_dispatch(ws, PROJECT_A, generation, WorkspaceCapability::View, now_s),
        Err(WorkspaceLeaseError::LeaseInactive { .. })
    ));
}

fn mv(x: f64, y: f64) -> GuestInputAction {
    GuestInputAction::PointerMove { x, y }
}

fn click(x: f64, y: f64, label: &str) -> GuestInputAction {
    GuestInputAction::Click {
        x,
        y,
        label: Some(label.into()),
    }
}

fn make_coordinator(
    dir: &std::path::Path,
) -> (
    Arc<WorkerWorkspaceLeaseManager>,
    Arc<BrowserTakeoverCoordinator>,
    Arc<InMemoryGuestDesktopBackend>,
    GuestDesktopCoordinator<InMemoryGuestDesktopBackend>,
) {
    let leases = Arc::new(WorkerWorkspaceLeaseManager::new(dir.to_path_buf()));
    let takeovers = Arc::new(BrowserTakeoverCoordinator::new());
    let backend = Arc::new(InMemoryGuestDesktopBackend::new());
    let coord = GuestDesktopCoordinator::new(
        Arc::clone(&leases),
        Arc::clone(&takeovers),
        Arc::clone(&backend),
        dir.join("guest-overlays"),
    );
    (leases, takeovers, backend, coord)
}

#[test]
fn two_guest_challenge_isolation_takeover_replan_restart_and_teardown() {
    let dir = crate::testing::TempDir::new();
    let (leases, _, _, coord) = make_coordinator(dir.path());
    let now_s = unix_now();
    let base_ms = now_ms();
    let act = |ws: &str, generation: u64, action: &GuestInputAction, dt: u64| {
        coord.dispatch_worker_action(PROJECT_A, ws, generation, action, now_s, base_ms + dt)
    };

    // 1. Two simultaneous isolated guests (Guest A & Guest B).
    let ga = alloc(&coord, "worker-a", "Alice (Design)");
    let gb = alloc(&coord, "worker-b", "Bob (QA)");
    assert_ne!(ga.guest_id, gb.guest_id);
    assert_ne!(ga.workspace_id, gb.workspace_id);
    assert_ne!(ga.generation, gb.generation);
    assert_ne!(ga.overlay_dir, gb.overlay_dir);
    assert!(ga.overlay_dir.exists() && gb.overlay_dir.exists());
    assert!(ga.limits.egress_restricted && ga.limits.cpu_cores == 2);

    // Isolated files + cross-guest traversal & backslash rejection.
    coord
        .write_guest_file(PROJECT_A, &ga.workspace_id, "notes/a.txt", b"secret-a")
        .unwrap();
    coord
        .write_guest_file(PROJECT_A, &gb.workspace_id, "notes/b.txt", b"secret-b")
        .unwrap();
    assert_eq!(
        coord
            .read_guest_file(PROJECT_A, &ga.workspace_id, "notes/a.txt")
            .unwrap(),
        b"secret-a"
    );
    for bad in [
        format!("../{}/notes/b.txt", gb.workspace_id),
        "/etc/passwd".into(),
        r"notes\..\b.txt".into(),
    ] {
        assert!(matches!(
            coord.read_guest_file(PROJECT_A, &ga.workspace_id, &bad),
            Err(GuestControlError::Backend(
                GuestDesktopError::CrossGuestAccessDenied { .. }
            ))
        ));
    }

    // 2. Concurrent named guest cursors + focus switching.
    let ptr_a = act(
        &ga.workspace_id,
        ga.generation,
        &click(240.0, 180.0, "Open Figma"),
        100,
    )
    .unwrap()
    .unwrap();
    let ptr_b = act(&gb.workspace_id, gb.generation, &mv(960.0, 540.0), 120)
        .unwrap()
        .unwrap();
    assert_eq!(ptr_a.kind, PointerKind::GuestPointer);
    assert_eq!(ptr_b.kind, PointerKind::GuestPointer);
    assert_eq!(ptr_a.worker_name, "Alice (Design)");
    assert_eq!(ptr_b.worker_name, "Bob (QA)");
    assert_ne!(ptr_a.surface_id, ptr_b.surface_id);

    let (ws_a, ws_b) = (ga.workspace_id.as_str(), gb.workspace_id.as_str());
    coord.set_focus(PROJECT_A, ws_b).unwrap();
    assert_eq!(coord.focused_workspace().as_deref(), Some(ws_b));
    coord.set_focus(PROJECT_A, ws_a).unwrap();
    assert_eq!(coord.focused_workspace().as_deref(), Some(ws_a));

    // 3. Exclusive human takeover of Guest A revokes A's worker input while B runs uninterrupted.
    let sig_a = coord.subscribe_lease_signal(&ga.workspace_id).unwrap();
    let sig_b = coord.subscribe_lease_signal(&gb.workspace_id).unwrap();
    let pre_release_tok = coord
        .issue_view_token(
            PROJECT_A,
            &ga.workspace_id,
            "viewer-0",
            30_000,
            base_ms + 150,
        )
        .unwrap();
    let tk_a = coord
        .take_control(PROJECT_A, &ga.workspace_id, "human-1", base_ms + 200)
        .unwrap();
    assert!(sig_a.borrow().paused && sig_a.borrow().epoch == tk_a.takeover_epoch);
    assert!(!sig_b.borrow().paused);

    assert!(matches!(
        coord.take_control(PROJECT_A, &ga.workspace_id, "human-2", base_ms + 210),
        Err(GuestControlError::HumanTakeoverActive { .. })
    ));
    assert!(matches!(
        act(&ga.workspace_id, ga.generation, &mv(10.0, 10.0), 220),
        Err(GuestControlError::HumanTakeoverActive { .. })
    ));
    let ptr_b2 = act(
        &gb.workspace_id,
        gb.generation,
        &click(400.0, 300.0, "Run E2E"),
        230,
    )
    .unwrap()
    .unwrap();
    assert_eq!(ptr_b2.worker_name, "Bob (QA)");

    coord
        .dispatch_human_input(
            PROJECT_A,
            &ga.workspace_id,
            &tk_a.lease_id,
            tk_a.takeover_epoch,
            &click(500.0, 420.0, "Approve OAuth"),
            base_ms + 250,
        )
        .unwrap();

    // 4. Release Guest A control -> controller & pre-release view token revoked -> ReplanRequired.
    let rel_a = coord
        .release_control(PROJECT_A, &ga.workspace_id, &tk_a.lease_id, "pol-v2")
        .unwrap();
    assert!(rel_a.requires_replan && rel_a.generation > ga.generation);
    assert!(rel_a.takeover_epoch > tk_a.takeover_epoch && !sig_a.borrow().paused);
    assert!(matches!(
        coord.view_frame(&pre_release_tok, PROJECT_A, &ga.workspace_id, base_ms + 280),
        Err(GuestControlError::InvalidViewToken)
    ));
    assert!(matches!(
        coord.dispatch_human_input(
            PROJECT_A,
            &ga.workspace_id,
            &tk_a.lease_id,
            tk_a.takeover_epoch,
            &mv(1.0, 1.0),
            base_ms + 300,
        ),
        Err(GuestControlError::InvalidControllerLease)
    ));
    assert!(matches!(
        act(&ga.workspace_id, ga.generation, &mv(20.0, 20.0), 310),
        Err(GuestControlError::StaleGeneration { .. })
    ));
    assert!(matches!(
        act(&ga.workspace_id, rel_a.generation, &mv(20.0, 20.0), 320),
        Err(GuestControlError::ReplanRequired { .. })
    ));
    let obs = coord
        .acknowledge_replan(PROJECT_A, &ga.workspace_id, rel_a.generation, base_ms + 330)
        .unwrap();
    assert_eq!(obs.generation, rel_a.generation);
    act(&ga.workspace_id, rel_a.generation, &mv(300.0, 300.0), 340).unwrap();

    // 5. Authenticated viewing + supervisor restart & viewer reconnect.
    let tok = coord
        .issue_view_token(
            PROJECT_A,
            &ga.workspace_id,
            "viewer-1",
            30_000,
            base_ms + 400,
        )
        .unwrap();
    assert_eq!(
        coord
            .view_frame(&tok, PROJECT_A, &ga.workspace_id, base_ms + 410)
            .unwrap()
            .generation,
        rel_a.generation
    );
    assert!(matches!(
        coord.view_frame(&tok, PROJECT_B, &ga.workspace_id, base_ms + 420),
        Err(GuestControlError::ProjectMismatch { .. })
    ));
    assert!(matches!(
        coord.view_frame(&tok, PROJECT_A, &gb.workspace_id, base_ms + 420),
        Err(GuestControlError::WorkspaceMismatch { .. })
    ));
    assert!(matches!(
        coord.view_frame(&tok, PROJECT_A, &ga.workspace_id, base_ms + 40_000),
        Err(GuestControlError::TokenExpired { .. })
    ));

    let paused = coord.on_supervisor_restart();
    assert_eq!(paused.len(), 2);
    assert!(sig_a.borrow().paused && sig_b.borrow().paused);
    assert!(matches!(
        coord.take_control(PROJECT_A, &ga.workspace_id, "human-3", base_ms + 505),
        Err(GuestControlError::PausedForReconciliation { .. })
    ));
    assert!(matches!(
        coord.view_frame(&tok, PROJECT_A, &ga.workspace_id, base_ms + 500),
        Err(GuestControlError::InvalidViewToken)
    ));
    assert!(matches!(
        act(&ga.workspace_id, rel_a.generation, &mv(1.0, 1.0), 510),
        Err(GuestControlError::PausedForReconciliation { .. })
    ));

    let rec_a = coord
        .reconcile_after_restart(PROJECT_A, &ga.workspace_id, "pol-v3")
        .unwrap();
    assert!(rec_a.generation > rel_a.generation);
    assert!(matches!(
        act(&ga.workspace_id, rel_a.generation, &mv(1.0, 1.0), 520),
        Err(GuestControlError::StaleGeneration { .. })
    ));
    let fresh_tok = coord
        .issue_view_token(
            PROJECT_A,
            &ga.workspace_id,
            "viewer-1",
            30_000,
            base_ms + 530,
        )
        .unwrap();
    assert_eq!(
        coord
            .view_frame(&fresh_tok, PROJECT_A, &ga.workspace_id, base_ms + 540)
            .unwrap()
            .generation,
        rec_a.generation
    );

    // 6. Secret suppression before pixels, pointer, and logs.
    let secret = "sk-live-super-secret-998877";
    coord
        .acknowledge_replan(PROJECT_A, &ga.workspace_id, rec_a.generation, base_ms + 550)
        .unwrap();
    let type_secret = GuestInputAction::TypeText {
        text: secret.into(),
        is_secret: true,
    };
    act(&ga.workspace_id, rec_a.generation, &type_secret, 560).unwrap();
    let redacted = coord
        .view_frame(&fresh_tok, PROJECT_A, &ga.workspace_id, base_ms + 570)
        .unwrap();
    assert!(redacted.redacted && redacted.jpeg_base64.is_none() && redacted.pointer.is_none());
    assert!(
        redacted
            .visible_log_entries
            .iter()
            .all(|e| !e.contains(secret))
    );

    // 7. Host personal desktop untouched + full teardown of both guests.
    assert!(ensure_preview_input_allowed(SessionWorkspaceMode::Personal).is_err());
    assert_eq!(
        pointer_kind_for_workspace(SessionWorkspaceMode::Personal),
        None
    );

    let ra = coord
        .teardown_guest(PROJECT_A, &ga.workspace_id, "done")
        .unwrap();
    let rb = coord
        .teardown_guest(PROJECT_A, &gb.workspace_id, "done")
        .unwrap();
    assert!(ra.overlay_removed && ra.lease_released && rb.overlay_removed && rb.lease_released);
    assert!(!ga.overlay_dir.exists() && !gb.overlay_dir.exists());
    assert_lease_inactive(&leases, &ga.workspace_id, rec_a.generation, now_s);
}

#[test]
fn personal_desktop_forbidden_and_honest_platform_gating_refuses_untested_hosts() {
    let dir = crate::testing::TempDir::new();
    let (_, _, _, coord) = make_coordinator(dir.path());
    assert!(matches!(
        coord.allocate_guest(guest_req(
            "worker-p",
            "Personal",
            SessionWorkspaceMode::Personal
        )),
        Err(GuestControlError::PersonalDesktopForbidden)
    ));
    assert!(!HostGuestDesktopProbe::current_platform().is_supported());
    let probes = [
        ("windows", "x86_64", true, true),
        ("linux", "x86_64", false, true),
        ("macos", "aarch64", true, false),
    ];
    for (os, arch, hv, img) in probes {
        assert!(matches!(
            HostGuestDesktopProbe::evaluate(os, arch, hv, img),
            GuestDesktopPlatformSupport::Unsupported { .. }
        ));
    }
    assert!(matches!(
        HostGuestDesktopProbe::evaluate("macos", "aarch64", true, true),
        GuestDesktopPlatformSupport::Supported { driver, .. } if driver == "apple-virtualization"
    ));

    let host_backend = Arc::new(HostGuestDesktopBackend::new());
    assert!(!host_backend.platform_support().is_supported());
    let host_coord = GuestDesktopCoordinator::new(
        Arc::new(WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf())),
        Arc::new(BrowserTakeoverCoordinator::new()),
        host_backend,
        dir.path().join("host-overlays"),
    );
    assert!(matches!(
        host_coord.allocate_guest(guest_req(
            "worker-h",
            "Host",
            SessionWorkspaceMode::GuestDesktop
        )),
        Err(GuestControlError::UnsupportedPlatform { .. })
    ));
}

#[cfg(unix)]
#[test]
fn symlink_file_and_dir_escapes_are_rejected_for_read_and_write() {
    let dir = crate::testing::TempDir::new();
    let (_, _, _, coord) = make_coordinator(dir.path());
    let ga = alloc(&coord, "worker-a", "A");
    let gb = alloc(&coord, "worker-b", "B");
    let b_file = coord
        .write_guest_file(PROJECT_A, &gb.workspace_id, "secret.txt", b"b-data")
        .unwrap();
    let outside = dir.path().join("outside-dir");
    std::fs::create_dir_all(&outside).unwrap();

    std::os::unix::fs::symlink(&b_file, ga.overlay_dir.join("link-file.txt")).unwrap();
    std::os::unix::fs::symlink(&outside, ga.overlay_dir.join("link-dir")).unwrap();

    for path in ["link-file.txt", "link-dir/escape.txt"] {
        assert!(matches!(
            coord.read_guest_file(PROJECT_A, &ga.workspace_id, path),
            Err(GuestControlError::Backend(
                GuestDesktopError::CrossGuestAccessDenied { .. }
            ))
        ));
        assert!(matches!(
            coord.write_guest_file(PROJECT_A, &ga.workspace_id, path, b"pwn"),
            Err(GuestControlError::Backend(
                GuestDesktopError::CrossGuestAccessDenied { .. }
            ))
        ));
    }
}

struct BarrierBackend {
    inner: InMemoryGuestDesktopBackend,
    entered: Arc<Barrier>,
    release: Arc<Barrier>,
    fail_teardown: bool,
}

impl GuestDesktopBackend for BarrierBackend {
    fn platform_support(&self) -> GuestDesktopPlatformSupport {
        self.inner.platform_support()
    }
    fn provision(&self, spec: &GuestDesktopSpec) -> Result<GuestDesktopHandle, GuestDesktopError> {
        self.inner.provision(spec)
    }
    fn dispatch_input(
        &self,
        guest_id: &str,
        actor_id: &str,
        actor_name: &str,
        action: &GuestInputAction,
        now_ms: u64,
    ) -> Result<Option<WorkerPointerEvent>, GuestDesktopError> {
        self.entered.wait();
        self.release.wait();
        self.inner
            .dispatch_input(guest_id, actor_id, actor_name, action, now_ms)
    }
    fn capture_frame(&self, g: &str, t: u64) -> Result<GuestFrameSnapshot, GuestDesktopError> {
        self.inner.capture_frame(g, t)
    }
    fn write_guest_file(&self, g: &str, p: &str, c: &[u8]) -> Result<PathBuf, GuestDesktopError> {
        self.inner.write_guest_file(g, p, c)
    }
    fn read_guest_file(&self, g: &str, p: &str) -> Result<Vec<u8>, GuestDesktopError> {
        self.inner.read_guest_file(g, p)
    }
    fn teardown(&self, guest_id: &str) -> Result<bool, GuestDesktopError> {
        if self.fail_teardown {
            return Err(GuestDesktopError::BackendFailure(
                "simulated vm teardown failure".into(),
            ));
        }
        self.inner.teardown(guest_id)
    }
}

#[tokio::test]
async fn concurrent_take_control_drains_live_in_flight_action_and_teardown_releases_lease_on_error()
{
    let dir = crate::testing::TempDir::new();
    let leases = Arc::new(WorkerWorkspaceLeaseManager::new(dir.path().to_path_buf()));
    let takeovers = Arc::new(BrowserTakeoverCoordinator::new());
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let backend = Arc::new(BarrierBackend {
        inner: InMemoryGuestDesktopBackend::new(),
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
        fail_teardown: true,
    });
    let coord = Arc::new(GuestDesktopCoordinator::new(
        Arc::clone(&leases),
        takeovers,
        backend,
        dir.path().join("overlays"),
    ));
    let ga = alloc(&coord, "worker-drain", "Drain");

    let (c1, ws1, gen1) = (Arc::clone(&coord), ga.workspace_id.clone(), ga.generation);
    let (now_s, ts) = (unix_now(), now_ms());
    let mut signal_rx = coord.subscribe_lease_signal(&ga.workspace_id).unwrap();
    let worker = std::thread::spawn(move || {
        c1.dispatch_worker_action(PROJECT_A, &ws1, gen1, &mv(50.0, 50.0), now_s, ts)
    });

    entered.wait();
    let (c2, ws2) = (Arc::clone(&coord), ga.workspace_id.clone());
    let takeover_thread =
        std::thread::spawn(move || c2.take_control(PROJECT_A, &ws2, "human-drain", ts + 10));
    let drain = std::time::Duration::from_secs(5);
    tokio::time::timeout(drain, signal_rx.wait_for(|s| s.paused))
        .await
        .expect("take_control should enter drain and pause worker signal")
        .unwrap();
    release.wait();

    worker.join().unwrap().unwrap();
    let lease = takeover_thread.join().unwrap().unwrap();
    assert_eq!(lease.drained_in_flight, 1);
    assert!(matches!(
        coord.teardown_guest(PROJECT_A, &ga.workspace_id, "cleanup"),
        Err(GuestControlError::Backend(
            GuestDesktopError::BackendFailure(_)
        ))
    ));
    assert_lease_inactive(&leases, &ga.workspace_id, ga.generation, now_s);
}

#[test]
fn view_frame_enforces_secret_guard_live_lease_and_replan_reconcile_guards() {
    let dir = crate::testing::TempDir::new();
    let (_, takeovers, _, coord) = make_coordinator(dir.path());
    let ts = now_ms();
    let ga = alloc(&coord, "worker-sec", "Sec");

    // Zero TTL rejected; non-paused guest rejects reconcile_after_restart.
    assert!(matches!(
        coord.issue_view_token(PROJECT_A, &ga.workspace_id, "v", 0, ts),
        Err(GuestControlError::InvalidTokenTtl)
    ));
    assert!(matches!(
        coord.reconcile_after_restart(PROJECT_A, &ga.workspace_id, "pol-v2"),
        Err(GuestControlError::NotPausedForReconciliation { .. })
    ));

    // Tampered token rejected; SecretGuard blanks jpeg_base64 and pointer; expired lease rejected.
    let tok = coord
        .issue_view_token(PROJECT_A, &ga.workspace_id, "v", 60_000, ts)
        .unwrap();
    let mut tampered = tok.clone();
    tampered.viewer_id = "attacker".into();
    assert!(matches!(
        coord.view_frame(&tampered, PROJECT_A, &ga.workspace_id, ts + 10),
        Err(GuestControlError::InvalidViewToken)
    ));

    takeovers.mark_secret_in_dom(&ga.workspace_id);
    let gated = coord
        .view_frame(&tok, PROJECT_A, &ga.workspace_id, ts + 20)
        .unwrap();
    assert!(gated.redacted && gated.jpeg_base64.is_none() && gated.pointer.is_none());

    let far_future_ms = ts + 7_200_000;
    let tok2 = coord
        .issue_view_token(PROJECT_A, &ga.workspace_id, "v", 60_000, far_future_ms)
        .unwrap();
    assert!(matches!(
        coord.view_frame(&tok2, PROJECT_A, &ga.workspace_id, far_future_ms + 10),
        Err(GuestControlError::Lease(
            WorkspaceLeaseError::LeaseExpired { .. }
        ))
    ));

    // acknowledge_replan rejects stale generation and active human takeover.
    assert!(matches!(
        coord.acknowledge_replan(PROJECT_A, &ga.workspace_id, ga.generation + 99, ts + 30),
        Err(GuestControlError::StaleGeneration { .. })
    ));
    let _tk = coord
        .take_control(PROJECT_A, &ga.workspace_id, "human-op", ts + 40)
        .unwrap();
    assert!(matches!(
        coord.acknowledge_replan(PROJECT_A, &ga.workspace_id, ga.generation, ts + 50),
        Err(GuestControlError::HumanTakeoverActive { .. })
    ));
}
