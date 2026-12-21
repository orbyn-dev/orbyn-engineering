//! Reusable Crew workflows through the Chief tool: save the current goal's plan, list the project's
//! templates, start a new goal plan from one with `{objective}` substitution, and refuse invalid,
//! secret, duplicate, unknown, cross-project and over-cap templates before they change anything.

use std::sync::Arc;

use orbyn_contracts::{
    BotEffort, CrewBotRole, CrewWorkflow, CrewWorkflowCheck, CrewWorkflowRole, CrewWorkflowStep,
    CrewWorkflowStepKind, PermissionMode, Run, RunState,
};
use serde_json::{Value, json};

use super::{NewProject, NewThread, TempDir, stub_core, test_bot, test_profile};
use crate::app::Core;
use crate::crew::autopilot::{Mode, ModeScope};
use crate::crew::goal::CrewGoalStore;
use crate::governance::approvals::RunScope;
use crate::store::Admission;
use crate::tools::mcp::McpBinding;

const PROMPT: &str = "Run as a Crew goal\nObjective: Correct CSV dates\nAcceptance: Account midnight is respected\nDelivery: patch";

fn plan() -> Value {
    json!({"action": "plan", "steps": [
        {"id":"fix","title":"Fix dates","kind":"work","depends_on":[],
         "role":"builder","prompt_template":"Fix {objective} in the export."},
        {"id":"verify","title":"Run the tests","kind":"check","depends_on":["fix"],
         "role":"tester","check":{"kind":"project","commands":["cargo test"]},
         "prompt_template":"Verify {objective}."},
        {"id":"review","title":"Review the changes","kind":"review",
         "depends_on":["fix","verify"],"role":"reviewer","review":true,
         "review_kind":"independent","prompt_template":"Review {objective}."}
    ]})
}

struct Fixture {
    _dir: TempDir,
    core: Arc<Core>,
    project: String,
    thread: String,
}

fn fixture() -> Fixture {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let repo = dir.path().join("workflow-repo");
    std::fs::create_dir(&repo).unwrap();
    crate::testing::run_git(&repo, &["init", "-q", "-b", "lead"]);
    crate::testing::run_git(
        &repo,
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
    let path = repo.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &path,
            name: "calendar",
            is_git: true,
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
            engine: "alpha".into(),
            model: None,
            cwd: path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let bot = test_bot(BotEffort::Default);
    let mut profile = test_profile(&project.id, bot.clone());
    profile.checks = vec!["cargo test".into()];
    for (name, role) in [
        ("qa", CrewBotRole::Tester),
        ("review", CrewBotRole::Reviewer),
    ] {
        profile.roster.push(orbyn_contracts::CrewBotConfig {
            id: name.into(),
            name: name.into(),
            role,
            provider: "codex".into(),
            ..bot.clone()
        });
    }
    let profiles = crate::crew::profile::ProjectCrewStore::new(core.store.clone());
    profiles
        .save_profile(&project.id, profile, None, "test")
        .unwrap();
    core.set_crew_autopilot_mode(&ModeScope::Crew(thread.id.clone()), Mode::Full)
        .unwrap();
    Fixture {
        _dir: dir,
        core,
        project: project.id,
        thread: thread.id,
    }
}

impl Fixture {
    fn binding(&self, run_id: &str) -> McpBinding {
        McpBinding {
            scope: RunScope {
                run_id: run_id.to_owned(),
                thread_id: self.thread.clone(),
                project_id: self.project.clone(),
                engine: "alpha".into(),
                family: "alpha".into(),
                mode: PermissionMode::Supervised,
                write_scope: None,
            },
            permission_prompt: false,
            skills: Vec::new(),
        }
    }

    fn admit(&self, actor: &str) -> Run {
        self.core
            .store
            .admit_run(Admission {
                thread_id: &self.thread,
                prompt: PROMPT,
                actor,
            })
            .unwrap()
    }

    async fn planning(&self) -> (McpBinding, String) {
        let pending = self
            .core
            .prepare_crew_goal(&self.thread, PROMPT)
            .await
            .unwrap();
        let binding = self.binding(&self.admit("person:crew_goal").id);
        self.core
            .store
            .record_planning_goal(&self.thread, &binding.scope.run_id, &pending)
            .unwrap();
        (binding, pending.baseline_head)
    }

    async fn delegate(&self, binding: &McpBinding, args: Value) -> Result<Value, String> {
        self.core
            .crew_delegate_tool(binding, &args)
            .await
            .map_err(|error| error.message)
    }
}

fn workflow_steps() -> Vec<CrewWorkflowStep> {
    vec![
        CrewWorkflowStep {
            id: "fix".into(),
            label: "Fix dates".into(),
            kind: CrewWorkflowStepKind::Work,
            role: CrewWorkflowRole::Builder,
            depends_on: Vec::new(),
            review: false,
            review_kind: None,
            check: None,
            prompt_template: Some("Fix {objective} in the export.".into()),
        },
        CrewWorkflowStep {
            id: "verify".into(),
            label: "Run the tests".into(),
            kind: CrewWorkflowStepKind::Check,
            role: CrewWorkflowRole::Tester,
            depends_on: vec!["fix".into()],
            review: false,
            review_kind: None,
            check: Some(CrewWorkflowCheck {
                kind: "project".into(),
                commands: vec!["cargo test".into()],
            }),
            prompt_template: Some("Verify {objective}.".into()),
        },
        CrewWorkflowStep {
            id: "review".into(),
            label: "Review the changes".into(),
            kind: CrewWorkflowStepKind::Review,
            role: CrewWorkflowRole::Reviewer,
            depends_on: vec!["fix".into(), "verify".into()],
            review: true,
            review_kind: Some("independent".into()),
            check: None,
            prompt_template: Some("Review {objective}.".into()),
        },
    ]
}

#[tokio::test]
async fn save_list_and_plan_from_a_template_roundtrip_preserves_steps_and_roles() {
    let f = fixture();
    let (lead, baseline) = f.planning().await;
    assert!(!baseline.is_empty());
    let created = f.delegate(&lead, plan()).await.unwrap();
    let goal_id = created["goal"]["id"].as_str().unwrap().to_owned();
    // Existing plan path is unchanged: the goal carries the plan-only fields and the template extras.
    assert_eq!(created["goal"]["plan"]["steps"][0]["role"], "builder");
    assert_eq!(created["goal"]["plan"]["steps"][2]["review"], true);
    assert_eq!(
        created["goal"]["plan"]["steps"][1]["check"]["commands"][0],
        "cargo test"
    );

    // Save the full template (prompts included by default).
    let saved = f
        .delegate(
            &lead,
            json!({"action":"save_workflow","goal_id":goal_id,"name":"Bug fix"}),
        )
        .await
        .unwrap();
    let workflow = &saved["workflow"];
    assert_eq!(workflow["name"], "Bug fix");
    assert_eq!(workflow["project_id"], f.project);
    let workflow_id = workflow["id"].as_str().unwrap().to_owned();
    assert_eq!(workflow["steps"][0]["role"], "builder");
    assert_eq!(workflow["steps"][1]["role"], "tester");
    assert_eq!(workflow["steps"][1]["check"]["kind"], "project");
    assert_eq!(workflow["steps"][2]["review"], true);
    assert_eq!(workflow["steps"][2]["review_kind"], "independent");
    assert_eq!(
        workflow["steps"][0]["prompt_template"],
        "Fix {objective} in the export."
    );
    assert_eq!(
        workflow["steps"][1]["prompt_template"],
        "Verify {objective}."
    );

    // include_prompts=false strips every prompt template; the list still shows the steps.
    let stripped = f
        .delegate(
            &lead,
            json!({"action":"save_workflow","goal_id":goal_id,"name":"No prompts","include_prompts":false}),
        )
        .await
        .unwrap();
    let stripped_id = stripped["workflow"]["id"].as_str().unwrap().to_owned();
    assert!(
        stripped["workflow"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .all(|step| step.get("prompt_template").is_none())
    );

    // List order, counts and inline steps.
    let listed = f.core.crew_project_workflows(&f.project).unwrap();
    assert_eq!(listed.project_id, f.project);
    let names: Vec<&str> = listed
        .workflows
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    assert_eq!(names, vec!["Bug fix", "No prompts"]);
    let bug = &listed.workflows[0];
    assert_eq!(bug.step_count, 3);
    assert_eq!(
        (
            bug.counts.work,
            bug.counts.check,
            bug.counts.review,
            bug.counts.delivery
        ),
        (1, 1, 1, 0)
    );
    assert_eq!(bug.steps, workflow_steps());
    assert!(
        listed.workflows[1]
            .steps
            .iter()
            .all(|step| step.prompt_template.is_none())
    );

    // Duplicate names are refused case-insensitively, before any new row.
    let duplicate = f
        .delegate(
            &lead,
            json!({"action":"save_workflow","goal_id":goal_id,"name":"bug fix"}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        duplicate,
        "A workflow named \"bug fix\" already exists in this project."
    );
    // A secret in a save argument is refused by crew_delegate's own secret guard.
    let secret = f
        .delegate(&lead, json!({"action":"save_workflow","goal_id":goal_id,"name":format!("ghp_{}", "b2".repeat(20))}))
        .await
        .unwrap_err();
    assert!(secret.contains("secret"), "{secret}");

    // The cap is 20 workflows per project; the 21st save is refused.
    for index in 3..=20 {
        f.delegate(
            &lead,
            json!({"action":"save_workflow","goal_id":goal_id,"name":format!("Extra {index}"),"include_prompts":false}),
        )
        .await
        .unwrap();
    }
    let capped = f
        .delegate(
            &lead,
            json!({"action":"save_workflow","goal_id":goal_id,"name":"One too many"}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        capped,
        "This project already has 20 saved workflows. Delete one before saving another."
    );

    // Close this goal and start a new planning turn for the next goal.
    f.core
        .store
        .finish_run(&lead.scope.run_id, RunState::Completed, None)
        .unwrap();
    f.core
        .store
        .control_crew_goal(&f.thread, &goal_id, "stop", None)
        .unwrap();
    let (next, _) = f.planning().await;

    // Unknown and other-project workflow ids are refused with the same sentence; the planning
    // request stays active and a valid template then plans.
    let unknown = f
        .delegate(&next, json!({"action":"plan","workflow_id":"wf-missing"}))
        .await
        .unwrap_err();
    assert_eq!(unknown, "That workflow was not found in this project.");
    let other_path = f._dir.path().join("other-repo");
    std::fs::create_dir(&other_path).unwrap();
    let other = f
        .core
        .store
        .add_project(NewProject {
            path: &other_path.to_string_lossy(),
            name: "other",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    assert_eq!(
        f.core
            .crew_workflow_for_plan(&other.id, &workflow_id)
            .unwrap_err()
            .public_message(),
        "That workflow was not found in this project."
    );

    // A malformed stored template is refused by the same plan rules and template rules.
    f.core
        .crew_delete_project_workflow(&f.project, &stripped_id)
        .unwrap();
    let mut broken = workflow_steps();
    broken[0].role = CrewWorkflowRole::Reviewer;
    f.core
        .store
        .insert_crew_workflow(&CrewWorkflow {
            id: "wf-broken".into(),
            project_id: f.project.clone(),
            name: "Broken".into(),
            version: 1,
            revision: String::new(),
            steps: broken,
            created_at: "now".into(),
            updated_at: "now".into(),
        })
        .unwrap();
    let invalid = f
        .delegate(&next, json!({"action":"plan","workflow_id":"wf-broken"}))
        .await
        .unwrap_err();
    assert_eq!(
        invalid,
        "Keep Reviewer and Tester independent from work step fix."
    );

    // Plan from the saved template with an objective override: plan fields stay the person's,
    // prompts substitute {objective}, and every template field survives on the new goal.
    let planned = f
        .delegate(
            &next,
            json!({"action":"plan","workflow_id":workflow_id,"objective":"the CSV export"}),
        )
        .await
        .unwrap();
    let plan_json = &planned["goal"]["plan"];
    assert_eq!(plan_json["objective"], "Correct CSV dates");
    let steps = plan_json["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0]["id"], "fix");
    assert_eq!(steps[0]["title"], "Fix dates");
    assert_eq!(steps[0]["role"], "builder");
    assert_eq!(
        steps[0]["prompt_template"],
        "Fix the CSV export in the export."
    );
    assert_eq!(steps[1]["kind"], "check");
    assert_eq!(steps[1]["depends_on"], json!(["fix"]));
    assert_eq!(steps[1]["check"]["commands"][0], "cargo test");
    assert_eq!(steps[1]["prompt_template"], "Verify the CSV export.");
    assert_eq!(steps[2]["kind"], "review");
    assert_eq!(steps[2]["role"], "reviewer");
    assert_eq!(steps[2]["review"], true);
    assert_eq!(steps[2]["review_kind"], "independent");
    assert_eq!(steps[2]["prompt_template"], "Review the CSV export.");

    // Replaying the plan action is refused: the planning request was consumed once.
    let replay = f
        .delegate(
            &next,
            json!({"action":"plan","workflow_id":workflow_id,"objective":"the CSV export"}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        replay,
        "A goal starts only from the person's current Team request."
    );

    // Deleting is project-scoped and 404-shaped for unknown/other-project ids.
    assert!(matches!(
        f.core.crew_delete_project_workflow(&other.id, &workflow_id),
        Err(crate::error::CoreError::NotFound(_))
    ));
    f.core
        .crew_delete_project_workflow(&f.project, &workflow_id)
        .unwrap();
    assert!(matches!(
        f.core
            .crew_delete_project_workflow(&f.project, &workflow_id),
        Err(crate::error::CoreError::NotFound(_))
    ));
    let after = f.core.crew_project_workflows(&f.project).unwrap();
    assert_eq!(after.workflows.len(), 19);
    assert!(after.workflows.iter().all(|row| row.id != workflow_id));
}

#[tokio::test]
async fn plan_errors_cover_both_sources_and_objective_misuse() {
    let f = fixture();
    let (lead, _) = f.planning().await;
    let both = f
        .delegate(
            &lead,
            json!({"action":"plan","workflow_id":"wf-any","steps":plan()["steps"]}),
        )
        .await
        .unwrap_err();
    assert_eq!(both, "Provide either steps or workflow_id, not both.");
    let neither = f
        .delegate(&lead, json!({"action":"plan"}))
        .await
        .unwrap_err();
    assert_eq!(neither, "Provide steps or workflow_id.");
    let objective = f
        .delegate(
            &lead,
            json!({"action":"plan","objective":"x","steps":plan()["steps"]}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        objective,
        "objective applies only when planning from a workflow."
    );
    // The ordinary steps path still plans cleanly after those refusals.
    let planned = f.delegate(&lead, plan()).await.unwrap();
    assert_eq!(
        planned["goal"]["plan"]["steps"].as_array().unwrap().len(),
        3
    );
}
