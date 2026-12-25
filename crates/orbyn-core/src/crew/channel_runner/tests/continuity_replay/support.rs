//! Shared replay harness: deterministic scripted engine, real-Core setup and reading helpers.
//!
//! Characterization fixtures for Order 0. No production code is changed; every event goes through
//! the real RunManager, Crew observer, channel runner, wake coordinator and store.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, BotSessionState, CrewBotConfig, CrewBotRole, CrewGoal,
    CrewGoalPlan, EngineCapabilities, EngineTier, PermissionMode, ThreadUsage, WorkspaceSetup,
};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use super::super::{NewProject, NewThread, TempDir, test_bot, test_profile};
use crate::CoreConfig;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::autopilot::{Mode, ModeScope};
use crate::error::Result as CoreResult;
use crate::governance::approvals::RunScope;
use crate::store::Admission;
use crate::tools::mcp::McpBinding;
use crate::util::{format_unix, unix_now};

const GOAL_PROMPT: &str = "Run as a Crew goal\nObjective: Replay the release patch\nAcceptance: Both bots finish their steps with evidence.\nDelivery: patch";

/// What one scripted engine run does. Deterministic and provider-free.
pub(super) enum ReplayPlan {
    /// Brief reply, then Completed.
    Text(String),
    /// Wait for the gate, then reply and complete.
    HoldText { gate: Arc<Notify>, text: String },
    /// One productive tool call, then silence until cancelled (a stalled worker).
    ProgressHold,
    /// Emit `before` productive steps, wait, emit `after` more, then complete.
    UsageBoundary {
        before: u32,
        release: Arc<Notify>,
        after: u32,
    },
    /// Emit `before` productive steps, wait, emit `after` more, then emit `text` and complete.
    UsageBoundaryText {
        before: u32,
        release: Arc<Notify>,
        after: u32,
        text: String,
    },
}

/// A scripted deterministic engine. No provider, process or network is started.
pub(super) struct ReplayDriver {
    id: String,
    /// Every run started: (thread_id, run_id, user_prompt).
    pub(super) runs: Arc<Mutex<Vec<(String, String, String)>>>,
    /// Usage events emitted so far, observed by trace (a).
    pub(super) emitted: Arc<AtomicUsize>,
    plan: Arc<dyn Fn(&str) -> ReplayPlan + Send + Sync>,
}

#[async_trait]
impl EngineDriver for ReplayDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: self.id.clone(),
            name: self.id.clone(),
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
        Ok(Some(ModelCatalog::engine(Vec::new())))
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> CoreResult<RunHandle> {
        self.runs.lock().unwrap().push((
            spec.thread_id.clone(),
            spec.run_id.clone(),
            spec.user_prompt.clone(),
        ));
        let plan = (self.plan)(&spec.user_prompt);
        let emitted = self.emitted.clone();
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let task = tokio::spawn(async move {
            match plan {
                ReplayPlan::Text(text) => {
                    send_text(&events, "replay", &text).await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                }
                ReplayPlan::HoldText { gate, text } => {
                    gate.notified().await;
                    send_text(&events, "replay", &text).await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                }
                ReplayPlan::ProgressHold => {
                    let call_id = "tool-progress";
                    for event in [
                        AgUiEvent::ToolCallStart {
                            tool_call_id: call_id.into(),
                            tool_call_name: "Read".into(),
                        },
                        AgUiEvent::ToolCallArgs {
                            tool_call_id: call_id.into(),
                            delta: "{\"path\":\"src/progress.rs\"}".into(),
                        },
                        AgUiEvent::ToolCallEnd {
                            tool_call_id: call_id.into(),
                        },
                    ] {
                        let _ = events.send(EngineEvent::Agui(event)).await;
                    }
                    stop.cancelled().await;
                }
                ReplayPlan::UsageBoundary {
                    before,
                    release,
                    after,
                } => {
                    for n in 0..before {
                        send_step(&events, "boundary", n).await;
                        emitted.fetch_add(1, Ordering::SeqCst);
                    }
                    release.notified().await;
                    for n in before..before + after {
                        send_step(&events, "boundary", n).await;
                        emitted.fetch_add(1, Ordering::SeqCst);
                    }
                    send_text(&events, "boundary", "finished continuously past step 20").await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                }
                ReplayPlan::UsageBoundaryText {
                    before,
                    release,
                    after,
                    text,
                } => {
                    for n in 0..before {
                        send_step(&events, "boundary", n).await;
                        emitted.fetch_add(1, Ordering::SeqCst);
                    }
                    release.notified().await;
                    for n in before..before + after {
                        send_step(&events, "boundary", n).await;
                        emitted.fetch_add(1, Ordering::SeqCst);
                    }
                    send_text(&events, "boundary", &text).await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                }
            }
        });
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}

async fn send_text(events: &mpsc::Sender<EngineEvent>, id: &str, text: &str) {
    for event in [
        AgUiEvent::TextMessageStart {
            message_id: id.to_owned(),
            role: "assistant".to_owned(),
        },
        AgUiEvent::TextMessageContent {
            message_id: id.to_owned(),
            delta: text.to_owned(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: id.to_owned(),
        },
    ] {
        let _ = events.send(EngineEvent::Agui(event)).await;
    }
}

/// One productive engine step: a distinct tool call plus its own reported usage. Tokens differ per
/// step so each request is a distinct billable attempt in the usage ledger.
async fn send_step(events: &mpsc::Sender<EngineEvent>, prefix: &str, n: u32) {
    let call_id = format!("step-{prefix}-{n}");
    for event in [
        AgUiEvent::ToolCallStart {
            tool_call_id: call_id.clone(),
            tool_call_name: "Read".into(),
        },
        AgUiEvent::ToolCallArgs {
            tool_call_id: call_id.clone(),
            delta: format!("{{\"path\":\"src/replay-{prefix}-{n}.rs\"}}"),
        },
        AgUiEvent::ToolCallEnd {
            tool_call_id: call_id,
        },
    ] {
        let _ = events.send(EngineEvent::Agui(event)).await;
    }
    let input = 100 + u64::from(n);
    let output = 10 + u64::from(n);
    let usage = ThreadUsage {
        total_tokens: Some(input + output),
        context_window: None,
        raw: json!({ "input_tokens": input, "output_tokens": output }),
    };
    let _ = events.send(EngineEvent::Usage(usage)).await;
}

pub(super) struct TeamSetup {
    // Keeps the temporary checkout/data directory alive for the test's lifetime; paths are read
    // through `repo_path` and `data_dir`.
    pub(super) _dir: TempDir,
    pub(super) core: Arc<Core>,
    pub(super) project_id: String,
    pub(super) lead_id: String,
    pub(super) repo_path: String,
    pub(super) data_dir: PathBuf,
    pub(super) turn_budget: u32,
    pub(super) runs: Arc<Mutex<Vec<(String, String, String)>>>,
    pub(super) emitted: Arc<AtomicUsize>,
}

pub(super) fn roster_bot(id: &str, role: CrewBotRole, provider: &str) -> CrewBotConfig {
    let mut bot = test_bot(BotEffort::Default);
    bot.id = id.to_owned();
    bot.name = id.to_owned();
    bot.role = role;
    bot.provider = provider.to_owned();
    bot
}

/// A real `Core` on one scripted engine (`alpha`), a trusted project, a Team thread and a Ready
/// profile. Goal fixtures bypass the `prepare_crew_goal` / `validate_crew_goal_start` preflight and
/// write the planning goal (baseline, checks) directly (see `start_goal`); the claim, dispatch,
/// launch, observation, proof and wake code paths are the real ones.
pub(super) async fn setup(
    plan: Arc<dyn Fn(&str) -> ReplayPlan + Send + Sync>,
    git: bool,
    goal: bool,
    turn_budget: u32,
    quiet_secs: i64,
    stall_secs: i64,
) -> TeamSetup {
    let dir = TempDir::new();
    let library = crate::testing::library(&dir.path().join("library"));
    let data_dir = dir.path().join("data");
    let mut config = CoreConfig::new(data_dir.clone(), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    config.crew_quiet_secs = quiet_secs;
    config.crew_stall_secs = stall_secs;
    let core = Arc::new(Core::open(config).unwrap());
    let runs = Arc::new(Mutex::new(Vec::new()));
    let emitted = Arc::new(AtomicUsize::new(0));
    let driver_plan = plan.clone();
    core.engines.register(Arc::new(ReplayDriver {
        id: "alpha".into(),
        runs: runs.clone(),
        emitted: emitted.clone(),
        plan: Arc::new(move |prompt: &str| driver_plan(prompt)),
    }));
    core.runs.ensure_crew_bound(&core);
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(library.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();

    let project_dir = dir.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    if git {
        crate::testing::run_git(&project_dir, &["init", "-q", "-b", "lead"]);
        crate::testing::run_git(
            &project_dir,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--allow-empty",
                "-qm",
                "initial",
            ],
        );
    }
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "project",
            is_git: git,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let lead = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: project_path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let mut profile = test_profile(&project.id, test_bot(BotEffort::Default));
    profile.turn_budget = turn_budget;
    if goal {
        profile.checks = vec!["true".into()];
        profile.roster = vec![
            roster_bot("backend", CrewBotRole::Builder, "alpha"),
            roster_bot("frontend", CrewBotRole::Builder, "alpha"),
        ];
    }
    let _ = core
        .crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();
    TeamSetup {
        _dir: dir,
        core,
        project_id: project.id,
        lead_id: lead.id,
        repo_path: project_path,
        data_dir,
        turn_budget,
        runs,
        emitted,
    }
}

pub(super) fn lead_binding(s: &TeamSetup, run_id: &str) -> McpBinding {
    McpBinding {
        scope: RunScope {
            run_id: run_id.to_owned(),
            thread_id: s.lead_id.clone(),
            project_id: s.project_id.clone(),
            engine: "alpha".into(),
            family: "alpha".into(),
            mode: PermissionMode::FullAccess,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    }
}

/// Creates the goal through the real planning action: record a planning goal with this checkout's
/// baseline and the profile's checks, admit the person's goal run, then let the Chief plan the steps.
///
/// Fixture shortcut: this bypasses the `prepare_crew_goal` / `validate_crew_goal_start` preflight
/// (`user_plan` prompt parsing/validation, `pin_crew_goal_origin`, `integrate::pin_checkout`
/// baseline/branch capture, checks secret scan and route admission). Those are replaced with fixed
/// patch delivery, branch `lead`, `checks = ["true"]` and the checkout HEAD, then the real
/// `action=plan` runs. Plan validation, claim, dispatch, launch, observation, proof and wake are
/// real; the preflight and PR/merge delivery are not covered.
/// Returns `(goal_id, chief_run_id)`.
pub(super) async fn start_goal(s: &TeamSetup, steps: Value) -> (String, String) {
    s.core
        .set_crew_autopilot_mode(&ModeScope::Crew(s.lead_id.clone()), Mode::Full)
        .unwrap();
    let output = crate::testing::git(std::path::Path::new(&s.repo_path), &["rev-parse", "HEAD"]);
    assert!(output.status.success(), "git rev-parse HEAD failed");
    let head = String::from_utf8(output.stdout).expect("git rev-parse output");
    let stamp = crate::util::now();
    let pending = CrewGoal {
        id: crate::util::new_id(),
        plan: CrewGoalPlan {
            objective: "Replay the release patch".into(),
            acceptance: "Both bots finish their steps with evidence.".into(),
            delivery: "patch".into(),
            steps: Vec::new(),
        },
        origin: None,
        baseline_head: head.trim().to_owned(),
        baseline_branch: Some("lead".into()),
        checks: vec!["true".into()],
        state: "planning".into(),
        attempts: Vec::new(),
        created_at: stamp.clone(),
        updated_at: stamp,
        summary: None,
    };
    let lead_run = s
        .core
        .store
        .admit_run(Admission {
            thread_id: &s.lead_id,
            prompt: GOAL_PROMPT,
            actor: "person:crew_goal",
        })
        .unwrap();
    s.core
        .store
        .record_planning_goal(&s.lead_id, &lead_run.id, &pending)
        .unwrap();
    let binding = lead_binding(s, &lead_run.id);
    let reply = s
        .core
        .crew_delegate_tool(&binding, &json!({ "action": "plan", "steps": steps }))
        .await
        .unwrap();
    let goal_id = reply["goal"]["id"].as_str().unwrap().to_owned();
    (goal_id, lead_run.id)
}

pub(super) fn worker_thread(s: &TeamSetup, bot_id: &str) -> Option<String> {
    s.core
        .crew_thread_bots(&s.lead_id)
        .unwrap()
        .bots
        .into_iter()
        .find(|bot| bot.bot_id == bot_id && bot.state == BotSessionState::Executing)
        .and_then(|bot| bot.worker_thread_id)
}

/// `(step_count, turns_used, turn_budget)` for a live channel bot run.
pub(super) fn active_snapshot(core: &Arc<Core>, child: &str) -> Option<(u32, u32, u32)> {
    let reg = core.crew.channel_runs.lock().unwrap();
    reg.active_by_child
        .get(child)
        .map(|entry| (entry.step_count, entry.turns_used, entry.turn_budget))
}

pub(super) fn effective_turns(turns_used: u32, step_count: u32) -> u32 {
    turns_used.saturating_add(step_count.saturating_sub(1))
}

/// `(all rows, billable rows)` in the request usage ledger for one run.
pub(super) fn ledger_rows(core: &Arc<Core>, run: &str) -> (usize, usize) {
    let rows = core.store.usage_requests_since(None).unwrap();
    let all = rows
        .iter()
        .filter(|row| row.run.as_deref() == Some(run))
        .count();
    let billable = rows
        .iter()
        .filter(|row| row.run.as_deref() == Some(run) && row.operation == "billable")
        .count();
    (all, billable)
}

pub(super) fn bot_results(core: &Arc<Core>, lead: &str) -> Vec<Value> {
    core.store
        .events_after(lead, 0, 5000)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == "crew.bot_result" => Some(value),
            _ => None,
        })
        .collect()
}

/// Assistant message bodies appended to the parent thread (bot outcome posts, not wake notes).
pub(super) fn parent_texts(core: &Arc<Core>, lead: &str) -> Vec<String> {
    core.store
        .events_after(lead, 0, 5000)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::TextMessageContent { delta, .. } => Some(delta),
            _ => None,
        })
        .collect()
}

pub(super) fn wake_prompts(core: &Arc<Core>, lead: &str) -> Vec<String> {
    core.store
        .list_queue(lead)
        .unwrap()
        .into_iter()
        .map(|message| message.prompt)
        .filter(|prompt| prompt.contains("<crew-bot-results"))
        .collect()
}

/// The `<crew-bot-results batch_run_id="...">` value of a wake prompt.
pub(super) fn wake_batch_run_id(prompt: &str) -> String {
    prompt
        .split_once("batch_run_id=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(batch, _)| batch.to_owned())
        .unwrap_or_default()
}

/// Every request usage ledger row in this fixture's database (trace (c) expects none).
pub(super) fn ledger_total(core: &Arc<Core>) -> usize {
    core.store.usage_requests_since(None).unwrap().len()
}

pub(super) fn consecutive_wakes(core: &Arc<Core>, lead: &str) -> u32 {
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .wake
        .consecutive_wakes_for(lead)
}

pub(super) fn has_pending_batches(core: &Arc<Core>, lead: &str) -> bool {
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .wake
        .has_pending_batches(lead)
}

/// Moves a worker's recorded events and its attempt start back so quiet/stall reads as elapsed
/// without sleeping for the production thresholds (the same fixture method as `checkpoint.rs`).
/// Fixture shortcut: it writes the store's event timestamps and goal attempt start directly, not
/// through a production API.
pub(super) fn backdate_worker(
    s: &TeamSetup,
    worker: &str,
    goal_id: &str,
    step_id: &str,
    seconds: i64,
) {
    let old = format_unix(unix_now() - seconds);
    let db = rusqlite::Connection::open(s.data_dir.join("orbyn.sqlite3")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute(
        "UPDATE thread_events SET ts = ?1 WHERE thread_id = ?2",
        rusqlite::params![old, worker],
    )
    .unwrap();
    s.core
        .store
        .mutate_current_crew_goal(&s.lead_id, goal_id, false, |goal| {
            if let Some(attempt) = goal
                .attempts
                .iter_mut()
                .find(|attempt| attempt.step_id == step_id && attempt.superseded_at.is_none())
            {
                attempt.started_at = Some(old.clone());
            }
            Ok(true)
        })
        .unwrap();
}
