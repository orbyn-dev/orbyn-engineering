//! Shared test setup for the Counterexamples Crew integration tests: a Core with one stub
//! engine (for the delegation path), trusted projects, team profiles, bindings and findings.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, BotFaceShape, Confidence, CounterexampleFinding,
    CounterexampleFixture, CounterexampleSample, CrewBotConfig, CrewBotRole, CrewId, CrewMember,
    CrewThreadMode, CrewTimestamp, CrewToken, CrewWorkMode, EngineCapabilities, EngineTier,
    FindingState, ModelInfo, PermissionMode, ProjectCrewProfile, ProjectCrewProfileState,
    RepairAssignment, RunnerCapabilities, RunnerFixture, RunnerIdentity, RunnerRequest,
    RunnerResponse, ScenarioCache, ScenarioDraft, ScenarioItem, ScenarioRule, ScenarioSpec,
    ScenarioStep, Thread, ViolationKind,
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use super::{RunnerFailure, ScenarioRunner, fixture_digest};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::Stamper;
use crate::crew::fixtures;
use crate::error::{CoreError, Result as CoreResult};
use crate::governance::approvals::RunScope;
use crate::testing::TempDir;
use crate::tools::mcp::McpBinding;

struct StubDriver;

#[async_trait]
impl EngineDriver for StubDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "alpha".into(),
            name: "Alpha".into(),
            tier: EngineTier::Acp,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: true,
                sandbox: true,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: std::env::current_exe().ok(),
            version: Some("1.0.0".into()),
            auth: Some(AuthState::NotApplicable),
            ..EngineProbe::default()
        }
    }

    async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
        Ok(Some(ModelCatalog::engine(Vec::<ModelInfo>::new())))
    }

    async fn start_run(&self, _: RunSpec, _: mpsc::Sender<EngineEvent>) -> CoreResult<RunHandle> {
        Err(CoreError::Invalid("unexpected run start".into()))
    }
}

fn config(dir: &TempDir) -> CoreConfig {
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    config
}

/// A Core with no registered engine: enough for planning-context and finding-escalation tests.
pub(super) fn plain_core(dir: &TempDir) -> Arc<Core> {
    Arc::new(Core::open(config(dir)).unwrap())
}

/// A Core with the stub "alpha" engine: enough for the delegation path used by dispatch tests.
pub(super) fn stub_core(dir: &TempDir) -> Arc<Core> {
    let core = Arc::new(Core::open(config(dir)).unwrap());
    core.engines.register(Arc::new(StubDriver));
    core.runs.ensure_crew_bound(&core);
    core
}

/// A trusted project at a fresh directory and its Chief thread on the stub engine.
pub(super) fn trusted_project(core: &Arc<Core>, dir: &TempDir, name: &str) -> (String, Thread) {
    let (project_id, thread) = untrusted_project(core, dir, name);
    core.store.trust_project(&project_id, "test").unwrap();
    (project_id, thread)
}

/// A project without trust or team configuration, for the untrusted-planning test.
pub(super) fn untrusted_project(core: &Arc<Core>, dir: &TempDir, name: &str) -> (String, Thread) {
    let path = dir.path().join(format!("project-{name}"));
    std::fs::create_dir_all(&path).unwrap();
    let project = fixtures::project(core, &path.to_string_lossy(), name, false);
    let thread = fixtures::thread(
        core,
        fixtures::ThreadSeed::new(
            &project.id,
            "Chief reviews",
            "alpha",
            &path.to_string_lossy(),
        ),
    );
    (project.id, thread)
}

pub(super) async fn call_tool(
    core: &Arc<Core>,
    binding: &McpBinding,
    tool: &str,
    args: &Value,
) -> (Value, bool) {
    let (text, failed) = core.crew_tool_text(binding, tool, args).await;
    (
        serde_json::from_str(&text).unwrap_or_else(|_| json!(text)),
        failed,
    )
}

pub(super) fn error_message(reply: &Value) -> String {
    reply["message"].as_str().unwrap_or_default().to_owned()
}

pub(super) fn bot(id: &str, role: CrewBotRole) -> CrewBotConfig {
    CrewBotConfig {
        id: id.into(),
        name: format!("{id} bot"),
        role,
        face_shape: BotFaceShape::Squircle,
        face_style: Default::default(),
        face_color: "#4F8EF7".into(),
        provider: "alpha".into(),
        model: "default".into(),
        effort: BotEffort::Default,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    }
}

pub(super) fn team_profile(project_id: &str) -> ProjectCrewProfile {
    ProjectCrewProfile {
        project_id: project_id.to_owned(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        roster: vec![
            bot("builder", CrewBotRole::Builder),
            bot("reviewer", CrewBotRole::Reviewer),
        ],
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        updated_at: None,
        bot_sunglasses: Default::default(),
    }
}

pub(super) async fn save_team_profile(core: &Arc<Core>, project_id: &str) {
    core.crew_save_project_profile(project_id, team_profile(project_id))
        .await
        .unwrap();
}

pub(super) fn binding(thread: &Thread, run_id: &str) -> McpBinding {
    McpBinding {
        scope: RunScope {
            run_id: run_id.to_owned(),
            thread_id: thread.id.clone(),
            project_id: thread.project_id.clone(),
            engine: "alpha".into(),
            family: "alpha".into(),
            mode: PermissionMode::FullAccess,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    }
}

fn append_message(core: &Arc<Core>, thread_id: &str, message_id: &str, role: &str, text: &str) {
    let events = [
        AgUiEvent::TextMessageStart {
            message_id: message_id.to_owned(),
            role: role.to_owned(),
        },
        AgUiEvent::TextMessageContent {
            message_id: message_id.to_owned(),
            delta: text.to_owned(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: message_id.to_owned(),
        },
    ];
    for event in events {
        core.store.append_thread_event(thread_id, &event).unwrap();
    }
}

/// Appends the person's turn message with the run-bound id a real turn uses.
pub(super) fn person_message(core: &Arc<Core>, thread_id: &str, run_id: &str, text: &str) {
    append_message(core, thread_id, &format!("{run_id}:prompt"), "user", text);
}

/// Appends a message authored by the assistant (never a person correction).
pub(super) fn assistant_message(core: &Arc<Core>, thread_id: &str, message_id: &str, text: &str) {
    append_message(core, thread_id, message_id, "assistant", text);
}

pub(super) fn repair_assignment(
    owner: &str,
    verifier: &str,
    task_id: Option<&str>,
) -> RepairAssignment {
    RepairAssignment {
        owner_bot_id: owner.into(),
        verifier_bot_id: Some(verifier.into()),
        task_id: task_id.map(str::to_owned),
        verifier_task_id: None,
        verification_started: false,
        note: None,
        assigned_at: "2026-12-16T00:00:00Z".into(),
    }
}

/// A finding row inserted directly, so finding lifecycle tests do not need a browser run.
pub(super) fn finding(
    project_id: &str,
    thread_id: Option<&str>,
    state: FindingState,
    assignment: Option<RepairAssignment>,
    attempts: u32,
    id: &str,
) -> CounterexampleFinding {
    CounterexampleFinding {
        id: id.into(),
        project_id: project_id.into(),
        scenario_id: "scenario-1".into(),
        scenario_version: 1,
        scenario_digest: "a".repeat(64),
        run_id: format!("run-{id}"),
        digest: format!("digest-{id}"),
        title: "Switching reviews keeps the detail".into(),
        state,
        confidence: Confidence::Repeatable,
        violation: ViolationKind::BodyMismatch,
        summary: "The detail header named #42 while the visible body belonged to #41.".into(),
        earliest: None,
        reduced: None,
        verification: None,
        assignment,
        attempts,
        source_revision: "abc123".into(),
        thread_id: thread_id.map(str::to_owned),
        created_at: "2026-12-16T00:00:00Z".into(),
        updated_at: "2026-12-16T00:00:00Z".into(),
    }
}

/// The allowlisted Reviews identity scenario used across the Counterexamples unit tests.
pub(super) fn scenario_spec() -> ScenarioSpec {
    ScenarioSpec {
        fixture: CounterexampleFixture::ReviewsSwitchIdentity,
        items: vec![
            ScenarioItem {
                key: "old".into(),
                label: "#41".into(),
                title: "First layer".into(),
            },
            ScenarioItem {
                key: "new".into(),
                label: "#42".into(),
                title: "Second layer".into(),
            },
        ],
        rule: ScenarioRule::Identity,
        steps: vec![
            ScenarioStep::Open,
            ScenarioStep::Select { item: "old".into() },
            ScenarioStep::Select { item: "new".into() },
        ],
        cache: ScenarioCache::Cold,
    }
}

pub(super) fn scenario_draft(
    title: &str,
    thread_id: Option<&str>,
    message_id: Option<&str>,
) -> ScenarioDraft {
    ScenarioDraft {
        title: title.into(),
        spec: scenario_spec(),
        thread_id: thread_id.map(str::to_owned),
        message_id: message_id.map(str::to_owned),
        decision_id: None,
    }
}

/// A Crew protocol task linked to `lead_thread` (so a needs_person escalation shows in its project).
pub(in crate::crew) fn crew_task(core: &Arc<Core>, lead_thread: &str, outcome: &str) -> String {
    let stamp = Stamper {
        crew_id: CrewId::new(format!("crew-{}", crate::util::new_id())).unwrap(),
        engine: CrewToken::new("alpha").unwrap(),
        member: CrewMember::new("lead-01").unwrap(),
        now: CrewTimestamp::new("2026-12-16T00:00:00Z").unwrap(),
    };
    let brief = stamp
        .brief(&json!({
            "kind": "implement",
            "outcome": outcome,
            "inputs": [],
            "files": [],
            "allowed_effects": ["read_repo"],
            "stop_when": ["Done."],
            "budget": { "turns": 5, "minutes": 10 }
        }))
        .unwrap();
    let key = stamp
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-1", "kind": "command",
                    "params": { "run": "exit 0" }, "proves": "The command exits 0." }],
                "protected_paths": []
            }),
            &brief.id,
        )
        .unwrap();
    let task = core
        .store
        .create_crew_task(&brief, &key, &format!("run-{}", crate::util::new_id()))
        .unwrap();
    core.store
        .add_crew_run(&task.id, lead_thread, "member-01")
        .unwrap();
    // The task ran and reached verification, as a real repair task does before a failed
    // verification escalates it; so the needs-you item is task_needs_person, not could_not_start.
    for state in ["routed", "running"] {
        core.store.move_crew_task(&task.id, state, None).unwrap();
    }
    core.store
        .begin_crew_verification(&task.id, "run-repair", None)
        .unwrap();
    task.id
}

#[derive(Debug)]
pub(super) struct VerifyRunner {
    pass: AtomicBool,
    fail_unseen: AtomicBool,
    digest: String,
}

impl VerifyRunner {
    pub(super) fn new(pass: bool, digest: &str) -> Arc<Self> {
        Arc::new(Self {
            pass: AtomicBool::new(pass),
            fail_unseen: AtomicBool::new(false),
            digest: digest.to_owned(),
        })
    }

    pub(super) fn set_pass(&self, pass: bool) {
        self.pass.store(pass, Ordering::SeqCst);
    }

    pub(super) fn set_fail_unseen(&self, fail: bool) {
        self.fail_unseen.store(fail, Ordering::SeqCst);
    }

    fn identity(&self) -> RunnerIdentity {
        RunnerIdentity {
            name: "verify-runner".into(),
            version: "1".into(),
            digest: self.digest.clone(),
        }
    }
}

fn target_of(request: &RunnerRequest) -> String {
    request
        .schedule
        .steps
        .iter()
        .rev()
        .find_map(|step| match step {
            ScenarioStep::Select { item } => Some(item.clone()),
            _ => None,
        })
        .unwrap_or_else(|| request.items[0].key.clone())
}

fn frames(request: &RunnerRequest, pass: bool) -> Vec<CounterexampleSample> {
    let target = target_of(request);
    let other = request
        .items
        .iter()
        .map(|item| item.key.clone())
        .find(|key| key != &target)
        .unwrap_or_else(|| target.clone());
    let loading = CounterexampleSample {
        seq: 0,
        t_ms: 0,
        phase: "loading".into(),
        selected: Some(target.clone()),
        detail: None,
        body: None,
        actions: Vec::new(),
        loading: true,
        completed: false,
        mutation_boundary: false,
    };
    let end = CounterexampleSample {
        seq: 1,
        t_ms: 16,
        phase: if pass { "settled" } else { "switching" }.into(),
        selected: Some(target.clone()),
        detail: Some(target.clone()),
        body: Some(if pass { target.clone() } else { other }),
        actions: Vec::new(),
        loading: false,
        completed: pass,
        mutation_boundary: false,
    };
    vec![loading, end]
}

#[async_trait]
impl ScenarioRunner for VerifyRunner {
    async fn capabilities(&self) -> std::result::Result<RunnerCapabilities, RunnerFailure> {
        let fixtures = [
            CounterexampleFixture::ReviewsSwitchIdentity,
            CounterexampleFixture::ReviewsSwitchIdentityFixture,
            CounterexampleFixture::InboxDraftPreservation,
            CounterexampleFixture::ChiefModelInheritance,
        ]
        .into_iter()
        .map(|fixture| RunnerFixture {
            fixture,
            version: "1".into(),
            digest: fixture_digest(fixture).into(),
        })
        .collect();
        Ok(RunnerCapabilities {
            name: "verify-runner".into(),
            version: "1".into(),
            digest: self.digest.clone(),
            fixtures,
            max_schedules: 2,
            budget_ms: 120_000,
            supports_variants: false,
        })
    }

    async fn run(
        &self,
        request: &RunnerRequest,
        _timeout: Duration,
        _cancel: watch::Receiver<bool>,
    ) -> std::result::Result<RunnerResponse, RunnerFailure> {
        let mut pass = self.pass.load(Ordering::SeqCst);
        if pass
            && self.fail_unseen.load(Ordering::SeqCst)
            && request.schedule.label == "unseen variation"
        {
            pass = false;
        }
        Ok(RunnerResponse {
            ok: true,
            runner: self.identity(),
            fixture: request.fixture,
            fixture_digest: fixture_digest(request.fixture).into(),
            error: None,
            completed: true,
            samples: frames(request, pass),
            duration_ms: 12,
            observed_tree: None,
        })
    }
}
