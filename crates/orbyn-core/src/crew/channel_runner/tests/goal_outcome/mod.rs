//! Order 4 Slice B: idle-goal outcome validation through the real check_idle_goal hook.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, AuthState, BotEffort, CrewGoal, CrewGoalPlan, EngineCapabilities, EngineTier,
    PermissionMode, RunState,
};
use serde_json::json;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile, wait_until};
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, ModelCatalog,
    RunHandle, RunSpec,
};
use crate::app::Core;
use crate::crew::autopilot::{Mode, ModeScope};
use crate::crew::goal::CrewGoalStore;
use crate::error::Result as CoreResult;
use crate::governance::approvals::RunScope;
use crate::store::Admission;
use crate::tools::mcp::McpBinding;

mod corrective;
mod edges;
mod waits;

struct LeadDriver {
    starts: Arc<AtomicUsize>,
    prompts: Arc<Mutex<Vec<String>>>,
    gate: Option<Arc<Notify>>,
}

#[async_trait]
impl EngineDriver for LeadDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "finisher".into(),
            name: "Finisher".into(),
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
        self.starts.fetch_add(1, Ordering::SeqCst);
        self.prompts.lock().unwrap().push(spec.prompt);
        let gate = self.gate.clone();
        let task = tokio::spawn(async move {
            if let Some(gate) = gate {
                gate.notified().await;
            }
            for event in [
                AgUiEvent::TextMessageStart {
                    message_id: "lead".into(),
                    role: "assistant".into(),
                },
                AgUiEvent::TextMessageContent {
                    message_id: "lead".into(),
                    delta: "Done.".into(),
                },
                AgUiEvent::TextMessageEnd {
                    message_id: "lead".into(),
                },
            ] {
                let _ = events.send(EngineEvent::Agui(event)).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        });
        Ok(RunHandle {
            cancel: CancellationToken::new(),
            task,
            input: None,
            control: None,
        })
    }
}

struct World {
    core: Arc<Core>,
    project_id: String,
    thread_id: String,
    driver: Arc<LeadDriver>,
    _dir: TempDir,
}

async fn world(dir: TempDir, gate: Option<Arc<Notify>>) -> World {
    let core = stub_core(&dir, Vec::new());
    let driver = Arc::new(LeadDriver {
        starts: Arc::new(AtomicUsize::new(0)),
        prompts: Arc::new(Mutex::new(Vec::new())),
        gate,
    });
    core.engines.register(driver.clone());
    let root = crate::testing::library(&dir.path().join("library"));
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project_dir = dir.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &project_path,
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "finisher".into(),
            model: None,
            cwd: project_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    core.crew_save_project_profile(
        &project.id,
        test_profile(&project.id, test_bot(BotEffort::Default)),
    )
    .await
    .unwrap();
    core.set_crew_autopilot_mode(&ModeScope::Crew(thread.id.clone()), Mode::Full)
        .unwrap();
    World {
        core,
        project_id: project.id,
        thread_id: thread.id,
        driver,
        _dir: dir,
    }
}

fn patch_plan() -> CrewGoalPlan {
    serde_json::from_value(json!({
        "objective": "Correct dates",
        "acceptance": "Midnight is respected",
        "delivery": "patch",
        "steps": [
            {"id":"dates","title":"Correct dates","kind":"work","depends_on":[]},
            {"id":"verify","title":"Run tests","kind":"check","depends_on":["dates"]},
            {"id":"review","title":"Review","kind":"review","depends_on":["dates"]}
        ]
    }))
    .unwrap()
}

fn pr_plan() -> CrewGoalPlan {
    serde_json::from_value(json!({
        "objective": "Correct dates",
        "acceptance": "Midnight is respected",
        "delivery": "pr",
        "steps": [
            {"id":"dates","title":"Correct dates","kind":"work","depends_on":[]},
            {"id":"verify","title":"Run tests","kind":"check","depends_on":["dates"]},
            {"id":"review","title":"Review","kind":"review","depends_on":["dates"]},
            {"id":"deliver","title":"Open PR","kind":"delivery","depends_on":["dates","verify","review"]}
        ]
    }))
    .unwrap()
}

fn seed(w: &World, plan: CrewGoalPlan, origin: Option<String>) -> String {
    w.core
        .store
        .create_crew_goal(&w.thread_id, plan, origin)
        .unwrap()
        .id
}

fn goal(w: &World) -> CrewGoal {
    w.core.store.crew_goal(&w.thread_id).unwrap().unwrap()
}

async fn wait_goal(w: &World, expect: impl Fn(&CrewGoal) -> bool) -> CrewGoal {
    wait_until(500, Duration::from_millis(10), || {
        w.core
            .store
            .crew_goal(&w.thread_id)
            .ok()
            .flatten()
            .filter(|goal| expect(goal))
    })
    .await
    .expect("expected goal state")
}

fn cap(w: &World) -> u32 {
    w.core.max_consecutive_wakes_for_project(&w.project_id)
}

fn claim(w: &World, goal_id: &str, step: &str, task: &str) {
    let (bot_id, bot_name) = if step == "review" {
        ("reviewer", "Reviewer")
    } else {
        ("builder", "Builder")
    };
    w.core
        .store
        .claim_crew_goal_step(
            &w.thread_id,
            goal_id,
            step,
            task,
            bot_id,
            bot_name,
            "This worker owns the step.",
        )
        .unwrap();
}

fn claim_chief(w: &World, goal_id: &str, step: &str, task: &str) {
    w.core
        .store
        .claim_crew_goal_step(
            &w.thread_id,
            goal_id,
            step,
            task,
            "chief",
            "Chief of Staff",
            "Verify the delivery.",
        )
        .unwrap();
}

fn mark(w: &World, task: &str, state: &str, evidence: Option<&str>) {
    w.core
        .store
        .mark_crew_goal_attempt(&w.thread_id, task, state, evidence)
        .unwrap();
}

fn pass_work(w: &World, goal_id: &str) {
    claim(w, goal_id, "dates", "task-work");
    mark(w, "task-work", "running", None);
    mark(w, "task-work", "succeeded", Some("RESULT: DONE"));
}

fn pass_gate(w: &World, goal_id: &str, step: &str, task: &str) {
    claim(w, goal_id, step, task);
    mark(w, task, "running", None);
    mark(w, task, "succeeded", Some("Verified HEAD base-head\nok"));
}

fn binding(w: &World, run_id: String) -> McpBinding {
    McpBinding {
        scope: RunScope {
            run_id,
            thread_id: w.thread_id.clone(),
            project_id: w.project_id.clone(),
            engine: "finisher".into(),
            family: "finisher".into(),
            mode: PermissionMode::Supervised,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    }
}
