use std::collections::BTreeSet;

use orbyn_contracts::{
    AuthState, Brief, CrewBotConfig, CrewBotRole, CrewGoalAttempt, CrewGoalPlan, CrewId,
    CrewMember, CrewTimestamp, CrewToken, EngineCapabilities, EngineCrewRole, EngineTier,
    ModelInfo, PermissionMode,
};
use serde_json::json;

use super::*;
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::crew::routing::kernel::ROUTING_INTEGRATION_KEY;
use crate::crew::routing::router::{RouteInput, route, route_via_registry};
use crate::crew::score::EvalHistory;
use crate::crew::session_view::redistribute::eligible_work_via_registry;
use crate::crew::stamp::Stamper;
use crate::crew::tiers::RouterConfig;
use crate::crew::view::EngineView;

fn test_engine(id: &str) -> EngineView {
    let mid = ["terra-1", "claude-sonnet-4"][usize::from(id == "claude")];
    let model: ModelInfo = serde_json::from_value(json!({
        "id": mid, "label": mid, "is_default": true, "custom": false, "options": [], "input_modalities": ["text"]
    }))
    .unwrap();
    EngineView {
        id: CrewToken::new(id).unwrap(),
        name: id.into(),
        family: id.into(),
        tier: EngineTier::Native,
        turned_off: false,
        installed: true,
        auth: AuthState::LoggedIn,
        broken: None,
        capabilities: EngineCapabilities {
            streaming: true,
            approvals: true,
            resume: true,
            mcp: true,
            sandbox: true,
            managed: true,
            permission_modes: PermissionMode::ALL.to_vec(),
            ..Default::default()
        },
        models: Some(vec![model]),
        used_percent: None,
        crew_refusal: None,
        crew_role: EngineCrewRole::Any,
        crew_role_reason: None,
    }
}

fn route_input<'a>(brief: &'a Brief, run: &str, default_engine: Option<&str>) -> RouteInput<'a> {
    RouteInput {
        brief,
        run_id: CrewId::new(run).unwrap(),
        created_at: CrewTimestamp::new("2026-12-18T10:00:00Z").unwrap(),
        role: None,
        lane: None,
        lane_keeps_lead: false,
        author_engine: None,
        lead_engine: None,
        default_engine: default_engine.map(str::to_owned),
        classes: None,
    }
}

fn open_core(integrations: &[&str]) -> (crate::testing::TempDir, Core) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_confine_workers = false;
    cfg.kernel_integrations = integrations.iter().map(|k| (*k).to_owned()).collect();
    (dir, Core::open(cfg).unwrap())
}

#[tokio::test]
async fn parity_replay_idempotency_fence_and_rollback() {
    let (_d1, legacy) = open_core(&[]);
    let (dir, core) = open_core(&[SUPERVISION_INTEGRATION_KEY, ROUTING_INTEGRATION_KEY]);
    assert!(!legacy.kernel_integration_selected(SUPERVISION_INTEGRATION_KEY));
    assert!(!legacy.kernel_integration_selected(ROUTING_INTEGRATION_KEY));
    assert!(core.kernel_integration_selected(SUPERVISION_INTEGRATION_KEY));
    assert!(core.kernel_integration_selected(ROUTING_INTEGRATION_KEY));

    let path = dir.path().join("h6-project");
    let project = fixtures::project(&core, &path.to_string_lossy(), "H6", false);
    let thread = fixtures::thread(
        &core,
        fixtures::ThreadSeed::new(&project.id, "Chief", "codex", &path.to_string_lossy()),
    );
    let s = &core.store;
    let counts = || {
        (
            s.list_threads(Some(&project.id), false).unwrap().len(),
            s.thread_event_tail(&thread.id, 100).unwrap().len(),
            s.list_approvals(None).unwrap().len(),
            s.crew_tasks_led_by(&thread.id).unwrap().len(),
            s.latest_run(&thread.id).unwrap().is_none(),
        )
    };
    let before = counts();
    assert!(before.4);

    let mk_bot = |id: &str, role: CrewBotRole, provider: &str| -> CrewBotConfig {
        serde_json::from_value(json!({
            "id": id, "name": id, "role": role, "provider": provider, "model": "default", "enabled": true
        }))
        .unwrap()
    };
    let mk_attempt = |step: &str, bot: &str, state: &str, sup: bool| -> CrewGoalAttempt {
        serde_json::from_value(json!({
            "task_id": format!("t-{step}-{bot}"), "step_id": step, "bot_id": bot, "bot_name": bot,
            "reason": "Owns it.", "state": state, "queued_at": "2026-12-18T10:00:00Z",
            "superseded_at": sup.then_some("2026-12-18T10:05:00Z")
        }))
        .unwrap()
    };
    let plan: CrewGoalPlan = serde_json::from_value(json!({
        "objective": "Ship", "acceptance": "Green", "delivery": "patch",
        "steps": [
            {"id": "S1", "title": "Build", "kind": "work", "depends_on": []},
            {"id": "S2", "title": "Review", "kind": "review", "depends_on": ["S1"]}
        ]
    }))
    .unwrap();
    let mk_scope = |owner: &'static str, task: &'static str, p: &str| WriteScope {
        owner,
        step_id: Some("S1"),
        task_id: task,
        bot_id: owner,
        worker_thread_id: None,
        declared: vec![p.to_owned()],
        observed: Vec::new(),
    };

    // 1. Parity: legacy vs registered supervision + routing.
    let scopes = [
        mk_scope("bot-a", "t-1", "src/core"),
        mk_scope("bot-b", "t-2", "src/core/lib.rs"),
    ];
    let want_conflicts = overlapping_writes(&scopes);
    let empty = BTreeSet::new();
    let roster = vec![
        mk_bot("builder-a", CrewBotRole::Builder, "claude"),
        mk_bot("reviewer-a", CrewBotRole::Reviewer, "codex"),
    ];
    let want_ready = eligible_work(&plan, &[], "active", &roster, &empty, &empty, 4);
    assert_eq!((want_conflicts.len(), want_ready.len()), (1, 1));
    let reg = core.integration_registry();
    for r in [legacy.integration_registry(), reg] {
        assert_eq!(overlapping_writes_via_registry(r, &scopes), want_conflicts);
        assert_eq!(
            eligible_work_via_registry(r, &plan, &[], "active", &roster, &empty, &empty, 4),
            want_ready
        );
    }
    let brief = Stamper {
        crew_id: CrewId::new("crew-h6").unwrap(),
        engine: CrewToken::new("claude").unwrap(),
        member: CrewMember::new("lead-01").unwrap(),
        now: CrewTimestamp::new("2026-12-18T10:00:00Z").unwrap(),
    }
    .brief(&json!({
        "kind": "implement", "outcome": "H6.", "inputs": [],
        "files": [{ "path": "crates/demo/src/**", "mode": "write" }],
        "allowed_effects": ["read_repo", "write_leased", "run_checks"],
        "stop_when": ["Tests pass."], "budget": { "turns": 10, "minutes": 15 }
    }))
    .unwrap();
    let engines = vec![test_engine("claude"), test_engine("codex")];
    let input = route_input(&brief, "run-h6", Some("codex"));
    let (cfg, hist) = (RouterConfig::default(), EvalHistory::default());
    let want_route = route(&input, &engines, &cfg, &hist).unwrap();
    let r1 = route_via_registry(reg, &input, &engines, &cfg, &hist).unwrap();
    let r2 = route_via_registry(reg, &input, &engines, &cfg, &hist).unwrap();
    assert!(r1 == want_route && r1 == r2);

    // 2. Replay idempotency on claimed/completed attempts: identical NoOp + 0 side effects.
    let claimed = vec![
        mk_attempt("S1", "builder-a", "succeeded", false),
        mk_attempt("S2", "reviewer-a", "running", false),
    ];
    let snap = SupervisionSnapshot {
        scopes: &[],
        redistribution: Some(RedistributionSnapshot {
            plan: &plan,
            attempts: &claimed,
            goal_state: "active",
            roster: &roster,
            live_bots: &empty,
            channel_busy: &empty,
            max_parallel: 4,
        }),
    };
    let (p1, p2) = (propose_supervision(&snap), propose_supervision(&snap));
    assert!(p1.write_conflicts.is_empty() && p1.redistributions.is_empty() && p1 == p2);
    assert_eq!(counts(), before);

    // 3. Fence-before-reroute: refuse unfenced worker; allow bot B only after fencing.
    for (active_none, queued, terminal) in [(false, 0, true), (true, 2, true), (true, 0, false)] {
        assert!(matches!(
            require_worker_fenced(active_none, queued, terminal),
            Err(CoreError::CrewTaskBusy(_))
        ));
    }
    require_worker_fenced(true, 0, true).unwrap();
    let bot_b = vec![mk_bot("bot-b", CrewBotRole::Builder, "codex")];
    let fenced = vec![mk_attempt("S1", "bot-a", "running", true)];
    let ready =
        eligible_work_via_registry(reg, &plan, &fenced, "active", &bot_b, &empty, &empty, 4);
    assert_eq!((ready.len(), ready[0].bot_id.as_str()), (1, "bot-b"));
    let reroute = route_via_registry(
        reg,
        &route_input(&brief, "run-fenced", None),
        &[test_engine("codex")],
        &cfg,
        &hist,
    )
    .unwrap();
    assert_eq!(reroute.engine.as_str(), "codex");

    // 4. Instant rollback via force_legacy and Core::shutdown().
    let check_overlap = || {
        assert_eq!(
            overlapping_writes_via_registry(reg, &scopes),
            want_conflicts
        );
    };
    reg.force_legacy(SUPERVISION_INTEGRATION_KEY);
    assert!(!core.kernel_integration_selected(SUPERVISION_INTEGRATION_KEY));
    assert!(core.kernel_integration_selected(ROUTING_INTEGRATION_KEY));
    check_overlap();
    core.shutdown().await;
    assert!(reg.is_shutdown());
    assert!(!core.kernel_integration_selected(SUPERVISION_INTEGRATION_KEY));
    assert!(!core.kernel_integration_selected(ROUTING_INTEGRATION_KEY));
    check_overlap();
}
