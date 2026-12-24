use std::sync::Arc;

use async_trait::async_trait;
use orbyn_contracts::{
    AuthState, BotEffort, ChiefCommsDowngradeReason, ChiefCommsMode, CrewGlobalSettings, CrewId,
    CrewMember, CrewThreadMode, CrewTimestamp, CrewToken, EngineCapabilities, EngineTier,
    PermissionMode, Thread,
};
use serde_json::json;
use tokio::sync::mpsc;

use super::ResolvedChiefComms;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::Stamper;
use crate::crew::channel_runner::tests::{
    NewProject, NewThread, TempDir, stub_core, test_bot, test_profile,
};
use crate::crew::profile::ProjectCrewStore;
use crate::error::{CoreError, Result as CoreResult};

struct TestDriver {
    id: String,
    family: String,
    tier: EngineTier,
    mcp: bool,
    direct_host_mcp: bool,
}

#[async_trait]
impl EngineDriver for TestDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: self.id.clone(),
            name: self.id.clone(),
            tier: self.tier,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: self.mcp,
                managed: true,
                permission_modes: PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
    }
    fn family(&self) -> String {
        self.family.clone()
    }
    fn uses_direct_host_mcp(&self) -> bool {
        self.direct_host_mcp
    }
    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: std::env::current_exe().ok(),
            auth: Some(AuthState::LoggedIn),
            ..EngineProbe::default()
        }
    }
    async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }
    async fn start_run(&self, _: RunSpec, _: mpsc::Sender<EngineEvent>) -> CoreResult<RunHandle> {
        Err(CoreError::Invalid("unexpected run start".into()))
    }
}

pub(super) fn reg(core: &Core, id: &str, family: &str, tier: EngineTier, mcp: bool) {
    reg_driver(core, id, family, tier, mcp, false);
}

fn reg_driver(core: &Core, id: &str, family: &str, tier: EngineTier, mcp: bool, host_mcp: bool) {
    core.engines.register(Arc::new(TestDriver {
        id: id.into(),
        family: family.into(),
        tier,
        mcp,
        direct_host_mcp: host_mcp,
    }));
}

pub(super) fn attach_formal_crew_worker(core: &Core, lead: &Thread, worker: &Thread) {
    let s = Stamper {
        crew_id: CrewId::new("crew-01").unwrap(),
        engine: CrewToken::new("claude").unwrap(),
        member: CrewMember::new("lead-01").unwrap(),
        now: CrewTimestamp::new("2026-11-12T09:00:00Z").unwrap(),
    };
    let brief = s
        .brief(&json!({
            "kind": "implement", "outcome": "Work task.", "inputs": [],
            "files": [{"path": "src/**", "mode": "write"}],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."], "budget": {"turns": 5, "minutes": 10}
        }))
        .unwrap();
    let key = s
        .answer_key(
            &json!({
                "checks": [{"id": "chk-scope", "kind": "file_scope",
                    "params": {"only": ["src/**"]}, "proves": "Scoped."}],
                "protected_paths": []
            }),
            &brief.id,
        )
        .unwrap();
    let task = core
        .store
        .create_crew_task(&brief, &key, &crate::util::new_id())
        .unwrap();
    core.store
        .add_crew_run(&task.id, &lead.id, "builder")
        .unwrap();
    core.store
        .set_crew_worker(&task.id, &worker.id, &lead.cwd, None)
        .unwrap();
}

pub(super) fn ready_project(core: &Core, dir: &TempDir) -> String {
    let project = core
        .store
        .add_project(NewProject {
            path: &dir.path().to_string_lossy(),
            name: "chief-comms",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "tester").unwrap();
    let profile = test_profile(&project.id, test_bot(BotEffort::Default));
    core.store
        .save_project_crew_profile(&profile, "tester")
        .unwrap();
    project.id
}

pub(super) fn thread(
    core: &Core,
    project_id: &str,
    engine: &str,
    relation: Option<&str>,
) -> Thread {
    core.store
        .create_thread(NewThread {
            project_id: project_id.into(),
            title: "chief".into(),
            engine: engine.into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: relation.map(str::to_owned),
            scratch: false,
        })
        .unwrap()
}

fn check(
    core: &Core,
    t: &Thread,
    bridge: bool,
    requested: ChiefCommsMode,
    effective: ChiefCommsMode,
    downgrade_reason: Option<ChiefCommsDowngradeReason>,
) {
    assert_eq!(
        core.resolve_chief_comms_mode_with(t, || bridge),
        ResolvedChiefComms {
            requested,
            effective,
            downgrade_reason,
        }
    );
}

#[test]
fn requested_mode_follows_thread_project_global_standard_precedence() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let project_id = ready_project(&core, &dir);
    let t = thread(&core, &project_id, "alpha", None);

    assert_eq!(
        core.requested_chief_comms_mode(&t),
        ChiefCommsMode::Standard
    );
    core.store
        .save_crew_global_settings(
            &CrewGlobalSettings {
                chief_comms_mode: Some(ChiefCommsMode::ToolOnly),
                ..Default::default()
            },
            "person",
        )
        .unwrap();
    assert_eq!(
        core.requested_chief_comms_mode(&t),
        ChiefCommsMode::ToolOnly
    );

    let mut profile = ProjectCrewStore::new(core.store.clone())
        .profile(&project_id)
        .unwrap();
    profile.chief_comms_mode = Some(ChiefCommsMode::Standard);
    core.store
        .save_project_crew_profile(&profile, "person")
        .unwrap();
    assert_eq!(
        core.requested_chief_comms_mode(&t),
        ChiefCommsMode::Standard
    );

    core.store
        .set_crew_thread_chief_comms_mode(&t.id, Some(ChiefCommsMode::ToolOnly), "person")
        .unwrap();
    assert_eq!(
        core.requested_chief_comms_mode(&t),
        ChiefCommsMode::ToolOnly
    );
    core.store
        .set_crew_thread_chief_comms_mode(&t.id, None, "person")
        .unwrap();
    assert_eq!(
        core.requested_chief_comms_mode(&t),
        ChiefCommsMode::Standard
    );
}

#[test]
fn synchronous_mcp_and_bridge_gates_resolve_or_downgrade_honestly() {
    use ChiefCommsDowngradeReason::*;
    use ChiefCommsMode::*;

    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    reg(&core, "native-mcp", "claude", EngineTier::Native, true);
    reg(&core, "native-no-mcp", "harness", EngineTier::Native, false);
    reg(
        &core,
        "term-no-mcp",
        "terminal",
        EngineTier::Terminal,
        false,
    );
    reg(&core, "acp-gemini", "gemini", EngineTier::Acp, true);
    reg(&core, "acp-agy", "antigravity", EngineTier::Acp, true);
    reg(&core, "opencode", "opencode", EngineTier::Acp, true);
    reg_driver(
        &core,
        "opencode-host",
        "opencode",
        EngineTier::Acp,
        true,
        true,
    );

    let project_id = ready_project(&core, &dir);
    core.store
        .save_crew_global_settings(
            &CrewGlobalSettings {
                chief_comms_mode: Some(ToolOnly),
                ..Default::default()
            },
            "person",
        )
        .unwrap();

    check(
        &core,
        &thread(&core, &project_id, "native-mcp", None),
        false,
        ToolOnly,
        ToolOnly,
        None,
    );
    for engine in ["native-no-mcp", "term-no-mcp", "unknown-engine"] {
        let t = thread(&core, &project_id, engine, None);
        check(&core, &t, true, ToolOnly, Standard, Some(EngineWithoutMcp));
    }

    let gemini_t = thread(&core, &project_id, "acp-gemini", None);
    check(
        &core,
        &gemini_t,
        false,
        ToolOnly,
        Standard,
        Some(McpBridgeUnavailable),
    );
    check(&core, &gemini_t, true, ToolOnly, ToolOnly, None);

    let agy_t = thread(&core, &project_id, "acp-agy", None);
    check(&core, &agy_t, false, ToolOnly, ToolOnly, None);

    // Default/unbound OpenCode runs via ACP (not direct host MCP) and must require the bridge.
    let opencode_acp = thread(&core, &project_id, "opencode", None);
    check(
        &core,
        &opencode_acp,
        false,
        ToolOnly,
        Standard,
        Some(McpBridgeUnavailable),
    );
    check(&core, &opencode_acp, true, ToolOnly, ToolOnly, None);
    // A direct-host driver (server-bound OpenCode/Cursor/Pi/Muse) does not need the bridge.
    let opencode_host = thread(&core, &project_id, "opencode-host", None);
    check(&core, &opencode_host, false, ToolOnly, ToolOnly, None);

    let solo_t = thread(&core, &project_id, "native-mcp", None);
    core.store
        .set_crew_thread_mode(&solo_t.id, CrewThreadMode::Solo)
        .unwrap();
    check(
        &core,
        &solo_t,
        true,
        ToolOnly,
        Standard,
        Some(NotTeamChiefThread),
    );

    let subagent_t = thread(&core, &project_id, "native-mcp", Some("subagent"));
    check(
        &core,
        &subagent_t,
        true,
        ToolOnly,
        Standard,
        Some(NotTeamChiefThread),
    );

    let standard_t = thread(&core, &project_id, "term-no-mcp", None);
    core.store
        .set_crew_thread_chief_comms_mode(&standard_t.id, Some(Standard), "person")
        .unwrap();
    check(&core, &standard_t, false, Standard, Standard, None);
}

#[test]
fn set_thread_mode_updates_snapshot_and_reprobe_preserves_profile_mode() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    reg(&core, "native-mcp", "claude", EngineTier::Native, true);
    let project_id = ready_project(&core, &dir);
    let t = thread(&core, &project_id, "native-mcp", None);

    let snap = core
        .set_thread_chief_comms_mode(&t.id, Some(ChiefCommsMode::ToolOnly))
        .unwrap();
    assert_eq!(snap.chief_comms_mode, Some(ChiefCommsMode::ToolOnly));
    assert_eq!(
        snap.effective_chief_comms_mode,
        Some(ChiefCommsMode::ToolOnly)
    );
    assert_eq!(snap.chief_comms_downgrade_reason, None);

    let cleared = core.set_thread_chief_comms_mode(&t.id, None).unwrap();
    assert_eq!(cleared.chief_comms_mode, None);
    assert_eq!(
        cleared.effective_chief_comms_mode,
        Some(ChiefCommsMode::Standard)
    );

    let subagent = thread(&core, &project_id, "native-mcp", Some("subagent"));
    assert!(
        core.set_thread_chief_comms_mode(&subagent.id, Some(ChiefCommsMode::ToolOnly))
            .is_err()
    );

    let crew_store = ProjectCrewStore::new(core.store.clone());
    let mut profile = crew_store.profile(&project_id).unwrap();
    profile.chief_comms_mode = Some(ChiefCommsMode::ToolOnly);
    crew_store
        .save_profile(&project_id, profile, None, "person")
        .unwrap();
    let proposal = crew_store
        .probe_and_propose(&project_id, Some(dir.path()), &[], "person")
        .unwrap();
    assert_eq!(
        proposal.profile.chief_comms_mode,
        Some(ChiefCommsMode::ToolOnly)
    );
}

#[test]
fn side_crew_and_formal_worker_threads_are_rejected_on_read_and_write() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    reg(&core, "native-mcp", "claude", EngineTier::Native, true);
    let project_id = ready_project(&core, &dir);
    core.store
        .save_crew_global_settings(
            &CrewGlobalSettings {
                chief_comms_mode: Some(ChiefCommsMode::ToolOnly),
                ..Default::default()
            },
            "person",
        )
        .unwrap();

    let lead = thread(&core, &project_id, "native-mcp", None);
    let side = thread(&core, &project_id, "native-mcp", Some("side"));
    let crew = thread(&core, &project_id, "native-mcp", Some("crew"));
    let worker = thread(&core, &project_id, "native-mcp", None);
    attach_formal_crew_worker(&core, &lead, &worker);

    for ineligible in [&side, &crew, &worker] {
        check(
            &core,
            ineligible,
            true,
            ChiefCommsMode::ToolOnly,
            ChiefCommsMode::Standard,
            Some(ChiefCommsDowngradeReason::NotTeamChiefThread),
        );
        assert!(matches!(
            core.set_thread_chief_comms_mode(&ineligible.id, Some(ChiefCommsMode::ToolOnly)),
            Err(CoreError::Invalid(_))
        ));
    }
}
