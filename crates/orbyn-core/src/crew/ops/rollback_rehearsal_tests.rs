//! Platform qualification & concurrent-job rollback rehearsal tests (#4450 / C05).

use std::sync::Arc;

use orbyn_contracts::{
    CrewBotConfig, CrewBotRole, CrewId, CrewMember, CrewTimestamp, CrewToken, CrewWorkflow,
    CrewWorkflowBinding, CrewWorkflowCheck, CrewWorkflowRole, CrewWorkflowStep,
    CrewWorkflowStepKind, NeedsYouKind, ProjectCrewProfile, ProjectCrewProfileState,
    ProvisionRoleWorkspaceRequest, RoleWorkspaceStatus, SessionWorkspaceMode, TaskSchedule,
    UpsertTask, WorkspaceRole,
};
use serde_json::json;

use super::rollback_rehearsal::{
    EvidenceClass, PlatformQualificationMatrix, QualificationError, QualificationEvidence,
    QualificationStatus, RollbackRehearsalReceipt, TargetPlatform,
};
use crate::app::{Core, CoreConfig};
use crate::crew::Stamper;
use crate::crew::capacity::{
    CapacityDecision, CapacityReservationRequest, CapacitySettlement, OperatingWindowBudget,
};
use crate::crew::fixtures::{self, ThreadSeed};
use crate::crew::workspaces::guest_desktop::test_backend::InMemoryGuestDesktopBackend;
use crate::crew::workspaces::{
    AllocateGuestRequest, BrowserTakeoverCoordinator, GuestDesktopCoordinator,
    GuestDesktopPlatformSupport, GuestInputAction, GuestResourceLimits,
    WorkerWorkspaceLeaseManager, WorkspaceCapability, WorkspaceLeaseError,
};
use crate::store::crew_workflow_revision;
use crate::testing::TempDir;
use crate::util::{format_unix, unix_now};

fn open_core(dir: &std::path::Path, crew_preview: bool) -> Core {
    let mut cfg = CoreConfig::new(dir.to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = crew_preview;
    cfg.crew_confine_workers = false;
    cfg.engines.lookup_latest = false;
    Core::open(cfg).expect("core opens")
}

fn seed_job(
    core: &Core,
    lead: &str,
    repo: &str,
    run: &str,
    ch: &str,
    ts: i64,
    appr: bool,
) -> String {
    let s = Stamper {
        crew_id: CrewId::new("crew-01").unwrap(),
        engine: CrewToken::new("claude").unwrap(),
        member: CrewMember::new("lead-01").unwrap(),
        now: CrewTimestamp::new("2026-12-21T09:00:00Z").unwrap(),
    };
    let brief_json = json!({
        "kind": "implement", "outcome": format!("Concurrent {run}"), "inputs": [],
        "files": [{ "path": "crates/demo/src/**", "mode": "write" }],
        "allowed_effects": ["read_repo", "write_leased", "run_checks"],
        "stop_when": ["Verified."], "budget": { "turns": 20, "minutes": 30 }
    });
    let key_json = json!({
        "checks": [{ "id": "chk-1", "kind": "command", "params": { "run": "echo ok" }, "proves": "ok" }],
        "protected_paths": []
    });
    let brief = s.brief(&brief_json).unwrap();
    let key = s.answer_key(&key_json, &brief.id).unwrap();
    let task = core.store.create_crew_task(&brief, &key, run).unwrap();
    core.store
        .add_crew_run(&task.id, lead, "member-01")
        .unwrap();

    let mut m = fixtures::merge_record(&task.id, repo, "main", run);
    (m.crew_id, m.merged_unix, m.merge_commit, m.not_verified) =
        ("crew-01".into(), ts, ch.repeat(40), json!([]));
    m.needs_person = Some("review before release".into());
    m.proof = json!({
        "task_checks": [{ "check": "chk-1", "outcome": "pass" }],
        "cost": { "tokens_in": 1_000, "tokens_out": 300, "cost_micros": 12_000 }
    });
    core.store.add_crew_merge(&m).unwrap();
    if appr {
        for (k, actor) in [
            ("held", "autopilot"),
            ("approved_once", "person"),
            ("hold_used", "autopilot"),
        ] {
            let body = json!({ "hold": "hold-4450", "decided_by": actor });
            core.store
                .add_crew_autopilot_event(&task.id, "crew-01", k, &body)
                .unwrap();
        }
    }
    task.id
}

fn save_roster_and_workflow(core: &Core, pid: &str) -> (CrewWorkflow, CrewWorkflowBinding) {
    use CrewWorkflowRole::{Builder, Reviewer, Tester};
    use CrewWorkflowStepKind::{Check, Review, Work};

    let mut profile = ProjectCrewProfile::unconfigured(pid);
    profile.state = ProjectCrewProfileState::Ready;
    profile.roster = [
        ("builder-1", CrewBotRole::Builder),
        ("tester-1", CrewBotRole::Tester),
        ("reviewer-1", CrewBotRole::Reviewer),
    ]
    .into_iter()
    .map(|(id, role)| CrewBotConfig {
        id: id.into(),
        name: id.into(),
        role,
        provider: "claude".into(),
        enabled: true,
        ..Default::default()
    })
    .collect();
    core.store
        .save_project_crew_profile(&profile, "test")
        .unwrap();

    let mk = |id: &str, kind, role, deps: &[&str]| CrewWorkflowStep {
        id: id.into(),
        label: format!("Step {id}"),
        kind,
        role,
        depends_on: deps.iter().map(|d| (*d).into()).collect(),
        review: kind == Review,
        review_kind: (kind == Review).then(|| "independent".into()),
        check: (kind == Check).then(|| CrewWorkflowCheck {
            kind: "project".into(),
            commands: vec!["cargo test".into()],
        }),
        prompt_template: Some(format!("For {{objective}}: {id}")),
    };
    let steps = vec![
        mk("fix", Work, Builder, &[]),
        mk("check", Check, Tester, &["fix"]),
        mk("review", Review, Reviewer, &["fix", "check"]),
    ];
    let name = "Rollback Qualification Flow";
    let rev = crew_workflow_revision(name, &steps);
    let wf = CrewWorkflow {
        id: "wf-rollback-4450".into(),
        project_id: pid.into(),
        name: name.into(),
        version: 1,
        revision: rev.clone(),
        steps,
        created_at: "2026-12-21T00:00:00Z".into(),
        updated_at: "2026-12-21T00:00:00Z".into(),
    };
    core.store.insert_crew_workflow(&wf).unwrap();
    let binding = CrewWorkflowBinding {
        workflow_id: wf.id.clone(),
        workflow_version: wf.version,
        workflow_revision: rev,
        objective_template: Some("Stabilize pilot release".into()),
    };
    (wf, binding)
}

fn task_req(pid: &str, name: &str, binding: Option<CrewWorkflowBinding>) -> UpsertTask {
    UpsertTask {
        id: None,
        project_id: pid.into(),
        thread_id: None,
        name: name.into(),
        prompt: format!("Execute {name}"),
        engine: "claude".into(),
        model: None,
        permission_mode: None,
        schedule: TaskSchedule {
            kind: "interval".into(),
            every_minutes: Some(60),
            time: None,
            weekdays: Vec::new(),
            utc_offset_minutes: 0,
            after_thread: None,
            only_on_success: false,
        },
        prerequisite: None,
        crew_workflow: binding,
        signature: None,
        secret: None,
        filters: Vec::new(),
        dedupe: None,
        max_age_seconds: None,
        timestamp_path: None,
    }
}

fn guest_req(pid: &str, w: &str) -> AllocateGuestRequest {
    AllocateGuestRequest {
        project_id: pid.into(),
        goal_id: "goal-4450".into(),
        task_id: format!("task-{w}"),
        attempt_number: 1,
        worker_id: w.into(),
        worker_name: w.into(),
        mode: SessionWorkspaceMode::GuestDesktop,
        expires_at: format_unix(unix_now() + 3600),
        policy_revision: "pol-v1".into(),
        limits: GuestResourceLimits::default(),
        display_width: 1440,
        display_height: 900,
    }
}

fn cap_req(w: &str) -> CapacityReservationRequest {
    CapacityReservationRequest {
        worker_id: w.into(),
        workers: 1,
        computers: 1,
        estimated_input_tokens: 1_500,
        estimated_output_tokens: 500,
        estimated_cost_micros: Some(25_000),
        spend_sensitive: true,
    }
}

fn ny_pairs(core: &Core) -> Vec<(String, NeedsYouKind)> {
    core.crew_needs_you()
        .unwrap()
        .items
        .into_iter()
        .map(|i| (i.id, i.kind))
        .collect()
}

fn ev_pairs(core: &Core, id: &str) -> Vec<(i64, String)> {
    core.store
        .crew_autopilot_events(id)
        .unwrap()
        .into_iter()
        .map(|e| (e.id, e.kind))
        .collect()
}

fn supported(p: &str, d: &str) -> GuestDesktopPlatformSupport {
    GuestDesktopPlatformSupport::Supported {
        platform: p.into(),
        driver: d.into(),
    }
}

#[test]
fn pilot_default_qualification_matrix_is_valid_and_honest_across_all_platforms() {
    use EvidenceClass::*;
    use TargetPlatform::*;

    let m = PlatformQualificationMatrix::pilot_default();
    assert_eq!(m.validate(), Ok(()));
    for p in TargetPlatform::ALL {
        assert!(!m.entries[&p].restrictions.is_empty());
        assert!(!m.is_qualified(p, LiveGuestDesktopHardware));
        assert!(!m.is_qualified(p, LocalModel) && !m.is_qualified(p, LiveIntegration));
    }
    for p in [MacOs, Linux] {
        assert!(m.is_qualified(p, BrowserSession) && m.is_qualified(p, GuestDesktopContract));
    }
    let win = &m.entries[&Windows].capabilities;
    assert_eq!(
        (
            win[&BrowserSession].status,
            win[&GuestDesktopContract].status,
            win[&LiveGuestDesktopHardware].status,
        ),
        (
            QualificationStatus::Unverified,
            QualificationStatus::ContractOnly,
            QualificationStatus::Blocked,
        )
    );
}

#[test]
fn hardware_promotion_and_tampering_checks_fail_closed() {
    use EvidenceClass::{BrowserSession, GuestDesktopContract, LiveGuestDesktopHardware};
    use QualificationError as E;
    use TargetPlatform::{Linux, MacOs, Windows};

    let mut m = PlatformQualificationMatrix::pilot_default();
    let mac_ok = supported("macos-aarch64", "apple-virtualization");
    let linux_ok = supported("linux-x86_64", "linux-kvm");
    let fake_probe = supported("macos-aarch64", "in-memory-test");
    let win_no = GuestDesktopPlatformSupport::Unsupported {
        platform: "windows-x86_64".into(),
        reason: "no qualified guest hypervisor driver".into(),
    };
    let sha_a = format!("sha256:{}", "a".repeat(64));
    let valid_hw = QualificationEvidence::hardware("hw-run-01", "apple-virtualization", sha_a);
    let before = m.clone();

    let prom = |m: &mut PlatformQualificationMatrix, p, s, ev| {
        m.promote_hardware_qualification(p, s, ev).unwrap_err()
    };
    let ev = QualificationEvidence::software(GuestDesktopContract, "guest_desktop_tests");
    assert!(matches!(
        prom(&mut m, MacOs, &mac_ok, ev),
        E::CrossClassEvidenceMismatch { .. }
    ));
    let hw = valid_hw.clone();
    assert!(matches!(
        prom(&mut m, MacOs, &fake_probe, hw),
        E::SyntheticDriverForbidden { .. }
    ));
    let hw = valid_hw.clone();
    assert!(matches!(
        prom(&mut m, MacOs, &linux_ok, hw),
        E::HostPlatformMismatch { .. }
    ));
    let sha_b = format!("sha256:{}", "b".repeat(64));
    let ev = QualificationEvidence::hardware("hw-1", "linux-kvm", sha_b);
    assert!(matches!(
        prom(&mut m, MacOs, &mac_ok, ev),
        E::DriverMismatch { .. }
    ));
    let ev = QualificationEvidence::hardware("hw-1", "apple-virtualization", "sha256:bad");
    assert_eq!(
        prom(&mut m, MacOs, &mac_ok, ev),
        E::HardwareEvidenceRequired { platform: MacOs }
    );
    let hw = valid_hw.clone();
    assert!(matches!(
        prom(&mut m, Windows, &win_no, hw),
        E::UnsupportedHostPromotion { .. }
    ));
    assert_eq!(m, before, "failed promotions must never mutate matrix");

    let mut c = m.clone();
    c.entries.get_mut(&Linux).unwrap().platform = MacOs;
    assert!(matches!(c.validate(), Err(E::PlatformKeyMismatch { .. })));

    let mut c = m.clone();
    let e = c.entries.get_mut(&MacOs).unwrap();
    e.capabilities.get_mut(&BrowserSession).unwrap().evidence[0].hardware_attested = true;
    assert!(matches!(
        c.validate(),
        Err(E::UnexpectedHardwareAttestation { .. })
    ));

    let mut c = m.clone();
    let e = c.entries.get_mut(&MacOs).unwrap();
    let h = e.capabilities.get_mut(&LiveGuestDesktopHardware).unwrap();
    h.status = QualificationStatus::Qualified;
    h.evidence.push(valid_hw.clone());
    h.evidence.push(QualificationEvidence::software(
        LiveGuestDesktopHardware,
        "fake",
    ));
    assert_eq!(
        c.validate(),
        Err(E::HardwareEvidenceRequired { platform: MacOs })
    );

    let mut c = m.clone();
    c.entries.get_mut(&Linux).unwrap().restrictions.clear();
    assert_eq!(
        c.validate(),
        Err(E::MissingRestrictionsDocumentation { platform: Linux })
    );

    assert_eq!(
        m.promote_hardware_qualification(MacOs, &mac_ok, valid_hw),
        Ok(())
    );
    assert!(m.is_qualified(MacOs, LiveGuestDesktopHardware));
}

#[test]
fn rollback_rehearsal_during_two_concurrent_jobs_drains_cleanly_and_reconciles_across_downgrade_and_reenable()
 {
    let dir = TempDir::new();
    let (data_dir, repo_dir) = (dir.path().join("data"), dir.path().join("repo"));
    std::fs::create_dir_all(&repo_dir).unwrap();
    let repo_path = repo_dir.to_string_lossy().to_string();

    let now_s = unix_now();
    let (now_ms, now_i64) = (u64::try_from(now_s).unwrap_or(0) * 1_000, now_s * 1_000);
    let (win_start, win_end) = ((now_s - 3_600) * 1_000, (now_s + 3_600) * 1_000);

    let leases = Arc::new(WorkerWorkspaceLeaseManager::new(data_dir.clone()));
    let takeovers = Arc::new(BrowserTakeoverCoordinator::new());
    let backend = Arc::new(InMemoryGuestDesktopBackend::new());
    let guests = GuestDesktopCoordinator::new(
        Arc::clone(&leases),
        Arc::clone(&takeovers),
        Arc::clone(&backend),
        data_dir.join("guests"),
    );

    // Phase 1: Two concurrent active jobs with persisted + runtime state.
    let core = open_core(&data_dir, true);
    let pid = fixtures::project(&core, &repo_path, "RollbackProj", false).id;
    core.store.trust_project(&pid, "test").unwrap();
    let (wf, binding) = save_roster_and_workflow(&core, &pid);
    let lead = fixtures::thread(&core, ThreadSeed::new(&pid, "Lead", "claude", &repo_path));

    let crew_req = task_req(&pid, "Crew Nightly", Some(binding.clone()));
    let crew_tid = core.save_task(crew_req, "test").unwrap().id;
    let plain_tid = core
        .save_task(task_req(&pid, "Plain Check", None), "test")
        .unwrap()
        .id;
    let seed = |run, ch, ts, appr| seed_job(&core, &lead.id, &repo_path, run, ch, ts, appr);
    let job1_id = seed("run-job-1", "b", now_s, true);
    let _job2_id = seed("run-job-2", "d", now_s + 5, false);

    let before_digest = core.crew_outcome_digest(&pid, win_start, win_end).unwrap();
    assert_eq!(before_digest.verified_count, 2);
    let before_ny = ny_pairs(&core);
    assert!(before_ny.contains(&(job1_id.clone(), NeedsYouKind::MergeWaiting)));
    let before_events = ev_pairs(&core, &job1_id);
    assert_eq!(before_events.len(), 3);

    core.crew_configure_window_capacity(
        &pid,
        OperatingWindowBudget {
            window_id: "win-4450".into(),
            window_start_utc_ms: now_i64 - 10_000,
            window_end_utc_ms: now_i64 + 86_400_000,
            timezone: "UTC".into(),
            max_concurrent_workers: 2,
            max_active_computers: 2,
            max_input_tokens: 20_000,
            max_output_tokens: 10_000,
            max_cost_micros: Some(500_000),
        },
    );
    let admit = |w: &str| match core.crew_reserve_window_capacity(&pid, cap_req(w), now_i64) {
        CapacityDecision::Admitted(r) => r.reservation_id,
        other => panic!("expected admitted for {w}, got {other:?}"),
    };
    let (res1_id, res2_id) = (admit("w1"), admit("w2"));
    let r = core.crew_window_capacity_snapshot(&pid, now_i64).reserved;
    assert_eq!((r.active_workers, r.active_computers), (2, 2));

    let prov = |run: &str, role| {
        let req = ProvisionRoleWorkspaceRequest {
            run_id: run.into(),
            role,
            worktree_path: None,
        };
        core.provision_role_workspace(&pid, req).unwrap().id
    };
    let (ws1_id, ws2_id) = (
        prov("run-job-1", WorkspaceRole::Qa),
        prov("run-job-2", WorkspaceRole::Backend),
    );
    let _ = core
        .crew_take_workspace_control(&pid, &ws1_id, "op-1")
        .unwrap();

    let g1 = guests.allocate_guest(guest_req(&pid, "w1")).unwrap();
    let g2 = guests.allocate_guest(guest_req(&pid, "w2")).unwrap();
    let active_jobs = 2usize;
    let tok = |ws: &str, op: &str| {
        let t = guests
            .issue_view_token(&pid, ws, op, 60_000, now_ms)
            .unwrap();
        assert!(guests.view_frame(&t, &pid, ws, now_ms).is_ok());
        t
    };
    let (t1, t2) = (tok(&g1.workspace_id, "op-1"), tok(&g2.workspace_id, "op-2"));
    let _ = guests
        .take_control(&pid, &g1.workspace_id, "op-1", now_ms)
        .unwrap();
    let acquired_takeovers = usize::from(core.crew.takeovers.status(&ws1_id, now_ms).active)
        + usize::from(takeovers.status(&g1.workspace_id, now_ms).active);
    assert_eq!(acquired_takeovers, 2);
    let mv = GuestInputAction::PointerMove { x: 100.0, y: 120.0 };
    assert!(
        guests
            .dispatch_worker_action(&pid, &g2.workspace_id, g2.generation, &mv, now_s, now_ms)
            .is_ok()
    );

    // Phase 2: Rollback while BOTH jobs are active (close admission -> revoke -> drain).
    core.crew_pause_window_capacity(&pid, Some("rollback_rehearsal".into()));
    let admission_closed = matches!(
        core.crew_reserve_window_capacity(&pid, cap_req("w3"), now_i64),
        CapacityDecision::Paused { .. }
    );

    let mut drained_jobs = 0usize;
    for (g, tok) in [(&g1, &t1), (&g2, &t2)] {
        if guests
            .teardown_guest(&pid, &g.workspace_id, "rollback")
            .unwrap()
            .lease_released
        {
            drained_jobs += 1;
        }
        assert!(
            guests
                .view_frame(tok, &pid, &g.workspace_id, now_ms)
                .is_err()
        );
        let auth = leases.authorize_dispatch(
            &g.workspace_id,
            &pid,
            g.generation,
            WorkspaceCapability::View,
            now_s,
        );
        assert!(matches!(
            auth,
            Err(WorkspaceLeaseError::LeaseInactive { .. })
        ));
    }
    for ws_id in [&ws1_id, &ws2_id] {
        let td = core.teardown_role_workspace(&pid, ws_id, true).unwrap();
        assert_eq!(td.status, RoleWorkspaceStatus::TornDown);
    }
    let revoked_takeovers = usize::from(!core.crew.takeovers.status(&ws1_id, now_ms).active)
        + usize::from(!takeovers.status(&g1.workspace_id, now_ms).active);

    let settle = CapacitySettlement {
        actual_input_tokens: 900,
        actual_output_tokens: 300,
        actual_cost_micros: Some(12_000),
    };
    for rid in [&res1_id, &res2_id] {
        core.crew_settle_window_capacity(&pid, rid, settle.clone())
            .unwrap();
    }
    let drained = core.crew_window_capacity_snapshot(&pid, now_i64);
    let remaining_active_leases =
        usize::from(leases.active_lease(&g1.workspace_id, &pid).is_some())
            + usize::from(leases.active_lease(&g2.workspace_id, &pid).is_some());
    drop(core);

    // Phase 3: Reopen Core with crew_preview = false (migration replay + feature-switch downgrade).
    let down = open_core(&data_dir, false);
    let blocked = task_req(&pid, "Blocked Crew", Some(binding.clone()));
    let allowed = task_req(&pid, "Allowed Plain", None);
    let downgrade_fail_closed = down.crew_project_workflows(&pid).is_err()
        && down.crew_workflow_dry_run(&pid, &binding).is_err()
        && down.crew_workspaces_state(&pid).is_err()
        && down.crew_needs_you().is_err()
        && down.crew_outcome_digest(&pid, win_start, win_end).is_err()
        && down.save_task(blocked, "test").is_err();
    let down_tasks = down.tasks().unwrap();
    let non_crew_schedules_intact = down_tasks
        .iter()
        .any(|t| t.id == plain_tid && t.crew_workflow.is_none() && t.enabled)
        && down.save_task(allowed, "test").is_ok();
    let approvals_intact = ev_pairs(&down, &job1_id) == before_events
        && down.store.crew_merge(&job1_id).unwrap().is_some();
    drop(down);

    // Phase 4: Re-enable crew_preview = true on Core::open and verify full reconciliation.
    let up = open_core(&data_dir, true);
    let wfs = up.crew_project_workflows(&pid).unwrap().workflows;
    let wf_ok = wfs
        .iter()
        .any(|w| w.id == wf.id && w.version == wf.version && w.revision == wf.revision)
        && up.crew_workflow_dry_run(&pid, &binding).unwrap().valid;
    let tasks = up.tasks().unwrap();
    let sched_ok =
        tasks.iter().any(|t| t.id == crew_tid) && tasks.iter().any(|t| t.id == plain_tid);
    let ny_ok = ny_pairs(&up) == before_ny && ev_pairs(&up, &job1_id) == before_events;
    let ws = up.crew_workspaces_state(&pid).unwrap();
    let ws_ok = ws
        .workspaces
        .iter()
        .all(|w| w.status == RoleWorkspaceStatus::TornDown)
        && ws.takeovers.iter().all(|t| !t.active);
    let digest_ok = up.crew_outcome_digest(&pid, win_start, win_end).unwrap() == before_digest;

    let receipt = RollbackRehearsalReceipt {
        admission_closed,
        acquired_takeovers,
        revoked_takeovers,
        active_jobs,
        drained_jobs,
        remaining_active_leases,
        remaining_reserved_workers: drained.reserved.active_workers,
        remaining_reserved_computers: drained.reserved.active_computers,
        downgrade_fail_closed,
        non_crew_schedules_intact,
        approvals_intact,
        reconciled_after_reenable: wf_ok && sched_ok && ny_ok && ws_ok && digest_ok,
    };
    assert!(
        receipt.is_clean(),
        "rollback rehearsal receipt must be clean: {receipt:?}"
    );
}
