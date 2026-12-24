//! Version 2 selection for Crew protocol starts (B4/B6): scheduled/background runs and
//! person-started protocol tasks resolve the roster bot's selection instead of the router's
//! model/effort, forward its model/effort/options, hold an unavailable saved choice for a
//! person, and inherit the new-thread account defaults when no roster selection exists.

use std::collections::BTreeMap;
use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewTaskFromBrief,
    CrewThreadMode, CrewWorkMode, ProjectCrewProfile, ProjectCrewProfileState, RouteAssigner,
    SELECTION_RECORD_VERSION, SelectionRecord, SelectionValue,
};
use serde_json::{Value, json};

use crate::agents::defaults::save_account_default;
use crate::crew::tests::support::harness::{Script, Turn, World, report, world, world_tiered};

fn project(w: &World) -> String {
    w.core.store.thread(&w.lead).unwrap().project_id
}

async fn crew_with(w: &World, name: &str, trigger: Value, turns: u32, minutes: u32) -> String {
    let body: orbyn_contracts::BackgroundCrewCreate = serde_json::from_value(json!({
        "project_id": project(w), "name": name, "template": "fix_failing_ci",
        "trigger": trigger, "budget": { "turns": turns, "minutes": minutes },
        "daily": { "runs": 100, "turns": 1000 }, "utc_offset_minutes": 600
    }))
    .unwrap();
    let crew = w.core.background_create(&body).await.unwrap();
    w.core.background_set_enabled(&crew.id, true).unwrap();
    crew.id
}

async fn crew(w: &World) -> String {
    crew_with(
        w,
        "Fix CI",
        json!({ "kind": "ci_failure", "branch": "main" }),
        10,
        30,
    )
    .await
}

fn good() -> Script {
    Arc::new(|n, root| {
        std::fs::write(root.join(format!("src/fix-{n}.txt")), "fixed\n").unwrap();
        Turn::Say(report("done"))
    })
}

fn task_of(w: &World, run: &orbyn_contracts::BackgroundRun) -> String {
    let mut tasks = w.core.store.crew_tasks_in_crew(&run.id).unwrap();
    assert_eq!(tasks.len(), 1, "one task per run");
    tasks.pop().expect("the run's one task").0.id
}

fn run_of(w: &World, crew: &str) -> orbyn_contracts::BackgroundRun {
    let page = crate::crew::Page::new(None, None).unwrap();
    let mut runs = w.core.background_runs(crew, page).unwrap().runs;
    assert_eq!(runs.len(), 1, "the crew has one run: {runs:?}");
    runs.pop().expect("the crew's run")
}

fn bot(id: &str, name: &str, role: CrewBotRole, model: &str, isolate: bool) -> CrewBotConfig {
    CrewBotConfig {
        skill_profile: None,
        face_style: Default::default(),
        id: id.into(),
        name: name.into(),
        role,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".into(),
        provider: "alpha".into(),
        model: model.into(),
        effort: BotEffort::Default,
        worktree_isolated: isolate,
        enabled: true,
    }
}

fn save_profile(w: &World, project: &str, roster: Vec<CrewBotConfig>) {
    let profile = ProjectCrewProfile {
        project_id: project.to_owned(),
        state: ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: CrewWorkMode::Isolated,
        max_parallel_bots: 4,
        turn_budget: 20,
        chief_wake_ceiling: None,
        execution_policy: None,
        cleanup_worktrees: true,
        max_depth: 1,
        checks: Vec::new(),
        detected_stack: Vec::new(),
        roster,
        updated_at: None,
        bot_sunglasses: Default::default(),
    };
    w.core
        .store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
}

fn record(model: &str, effort: Option<&str>, options: &[(&str, &str)]) -> SelectionRecord {
    SelectionRecord {
        version: SELECTION_RECORD_VERSION,
        provider: "alpha".into(),
        model: model.into(),
        effort: effort.map(|id| SelectionValue {
            id: id.into(),
            label: Some(match id {
                "medium" => "Medium".to_owned(),
                other => other.to_owned(),
            }),
        }),
        options: options
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
        identity: None,
        legacy_original: None,
    }
}

fn engine_selections(w: &World, worker: &str) -> Vec<Value> {
    w.core
        .store
        .events_after(worker, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom { name, value } if name == "engine.selection" => Some(value),
            _ => None,
        })
        .collect()
}

fn selected_worker(w: &World, task: &str) -> Value {
    let worker = w
        .core
        .store
        .crew_run(task)
        .unwrap()
        .unwrap()
        .worker_thread_id
        .expect("the worker thread");
    let selections = engine_selections(w, &worker);
    selections
        .last()
        .cloned()
        .expect("engine.selection recorded")
}

#[tokio::test]
async fn a_scheduled_run_forwards_the_roster_bots_v2_selection() {
    let w = world_tiered(true, good(), &[("alpha", false)], true).await;
    let project = project(&w);
    save_profile(
        &w,
        &project,
        vec![bot(
            "builder",
            "Builder",
            CrewBotRole::Builder,
            "alpha-model",
            false,
        )],
    );
    w.core
        .save_crew_bot_selection(
            None,
            "builder",
            Some(&record("alpha-lead", Some("medium"), &[])),
        )
        .unwrap();
    let id = crew_with(
        &w,
        "Scheduled CI",
        json!({ "kind": "schedule", "every_hours": 1 }),
        10,
        30,
    )
    .await;
    let run = w
        .core
        .crew_background_start(&id, "schedule", "listener")
        .await
        .unwrap();
    let task = task_of(&w, &run);
    w.until_state(&task, "passed").await;

    let lead = w.core.store.thread(&run.id).unwrap();
    assert_eq!(lead.engine, "alpha");
    assert_eq!(lead.model.as_deref(), Some("alpha-lead"));
    assert_eq!(lead.effort.as_deref(), Some("medium"));
    let chosen = selected_worker(&w, &task);
    assert_eq!(chosen["model"], "alpha-lead", "{chosen}");
    assert_eq!(chosen["effort"], "medium", "{chosen}");
    let route = w
        .core
        .store
        .crew_route_decisions(&task)
        .unwrap()
        .pop()
        .expect("route decision");
    assert_eq!(route.engine.as_str(), "alpha");
    assert_eq!(route.model.as_str(), "alpha-lead");
    assert_eq!(route.assigned_by, RouteAssigner::Lead);
    assert_eq!(
        route
            .requested
            .as_ref()
            .and_then(|requested| requested.model.as_ref())
            .map(|model| model.as_str()),
        Some("alpha-lead")
    );
}

#[tokio::test]
async fn a_projects_bot_selection_overrides_the_global_default_record() {
    let w = world_tiered(true, good(), &[("alpha", false)], true).await;
    let project = project(&w);
    save_profile(
        &w,
        &project,
        vec![
            bot(
                "builder",
                "Builder",
                CrewBotRole::Builder,
                "alpha-model",
                false,
            ),
            bot(
                "designer",
                "Designer",
                CrewBotRole::Designer,
                "alpha-model",
                true,
            ),
        ],
    );
    // Global default-roster records: the chosen builder and another bot both have one.
    w.core
        .save_crew_bot_selection(
            None,
            "builder",
            Some(&record(
                "alpha-model",
                Some("medium"),
                &[("service_tier", "priority")],
            )),
        )
        .unwrap();
    w.core
        .save_crew_bot_selection(
            None,
            "designer",
            Some(&record(
                "alpha-model",
                Some("medium"),
                &[("service_tier", "priority")],
            )),
        )
        .unwrap();
    // The project's own builder record wins over the global default-roster record:
    // project scope > global scope > legacy fields, on the chosen builder bot only.
    w.core
        .crew_save_bot_selection(
            &project,
            "builder",
            record(
                "alpha-model",
                Some("medium"),
                &[("service_tier", "standard")],
            ),
        )
        .await
        .unwrap();
    let id = crew(&w).await;
    let run = w.core.crew_background_run_now(&id, "user").await.unwrap();
    let task = task_of(&w, &run);
    w.until_state(&task, "passed").await;
    let lead = w.core.store.thread(&run.id).unwrap();
    assert_eq!(lead.model.as_deref(), Some("alpha-model"));
    assert_eq!(lead.effort.as_deref(), Some("medium"));
    assert_eq!(
        lead.options.get("service_tier").map(String::as_str),
        Some("standard")
    );
    let chosen = selected_worker(&w, &task);
    assert_eq!(chosen["model"], "alpha-model", "{chosen}");
    assert_eq!(chosen["effort"], "medium", "{chosen}");
    assert_eq!(chosen["options"]["service_tier"], "standard", "{chosen}");
}

#[tokio::test]
async fn a_run_without_a_roster_bot_inherits_the_new_thread_account_default() {
    let w = world(true, good()).await;
    let project = project(&w);
    save_account_default(
        &w.core,
        "alpha",
        &record("alpha-model", None, &[("service_tier", "priority")]),
    )
    .unwrap();
    let id = crew(&w).await;
    let run = w.core.crew_background_run_now(&id, "user").await.unwrap();
    let task = task_of(&w, &run);
    w.until_state(&task, "passed").await;
    let lead = w.core.store.thread(&run.id).unwrap();
    // The same fallback the new-thread path uses: project default > account default > remembered.
    let comparison = w
        .core
        .create_thread(orbyn_contracts::CreateThread {
            project_id: Some(project),
            engine: "alpha".into(),
            model: None,
            title: None,
            worktree: None,
            branch_name_seed: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: BTreeMap::new(),
        })
        .await
        .unwrap();
    assert_eq!(lead.model, comparison.model);
    assert_eq!(lead.effort, comparison.effort);
    assert_eq!(lead.options, comparison.options);
    assert_eq!(lead.model.as_deref(), Some("alpha-model"));
    assert_eq!(
        lead.options.get("service_tier").map(String::as_str),
        Some("priority")
    );
}

#[tokio::test]
async fn an_unsupported_saved_effort_holds_the_run_for_a_person() {
    let w = world(true, good()).await;
    let project = project(&w);
    save_profile(
        &w,
        &project,
        vec![bot(
            "builder",
            "Builder",
            CrewBotRole::Builder,
            "alpha-model",
            false,
        )],
    );
    // The fake `alpha` model offers no effort setting, so a saved `high` cannot run.
    w.core
        .save_crew_bot_selection(
            None,
            "builder",
            Some(&record(
                "alpha-model",
                Some("high"),
                &[("service_tier", "priority")],
            )),
        )
        .unwrap();
    let id = crew(&w).await;
    let returned = w.core.crew_background_run_now(&id, "user").await.unwrap();
    assert_eq!(
        returned.state,
        orbyn_contracts::BackgroundRunState::NeedsReview
    );
    let why = returned.review_reason.clone().unwrap_or_default();
    assert!(
        why.contains("saved Effort 'high'") && why.contains("no unique match"),
        "{why}"
    );
    let run = run_of(&w, &id);
    assert_eq!(run.state, orbyn_contracts::BackgroundRunState::NeedsReview);
    let task = task_of(&w, &run);
    assert_eq!(
        w.core.store.crew_task(&task).unwrap().unwrap().state,
        "needs_person"
    );
    assert!(
        w.core
            .store
            .crew_run(&task)
            .unwrap()
            .unwrap()
            .worker_thread_id
            .is_none(),
        "no worker thread starts for an unavailable saved selection"
    );
    assert!(w.sent_to(&run.id).is_empty(), "the lead runs no engine");
}

#[tokio::test]
async fn a_stale_saved_model_is_refused_never_substituted() {
    let w = world(true, good()).await;
    let project = project(&w);
    save_profile(
        &w,
        &project,
        vec![bot(
            "builder",
            "Builder",
            CrewBotRole::Builder,
            "alpha-model",
            false,
        )],
    );
    w.core
        .save_crew_bot_selection(
            None,
            "builder",
            Some(&record("gone-model", None, &[("service_tier", "priority")])),
        )
        .unwrap();
    let id = crew(&w).await;
    let returned = w.core.crew_background_run_now(&id, "user").await.unwrap();
    assert_eq!(
        returned.state,
        orbyn_contracts::BackgroundRunState::NeedsReview
    );
    let why = returned.review_reason.clone().unwrap_or_default();
    assert!(
        why.contains("NoSilentModelSwap") && why.contains("gone-model"),
        "{why}"
    );
    let run = run_of(&w, &id);
    let task = task_of(&w, &run);
    assert_eq!(
        w.core.store.crew_task(&task).unwrap().unwrap().state,
        "needs_person"
    );
    assert!(
        w.core
            .store
            .crew_run(&task)
            .unwrap()
            .unwrap()
            .worker_thread_id
            .is_none()
    );
}

#[tokio::test]
async fn a_person_started_protocol_task_uses_the_roster_bots_v2_selection() {
    let w = world_tiered(true, good(), &[("alpha", false)], true).await;
    let project = project(&w);
    save_profile(
        &w,
        &project,
        vec![bot(
            "builder",
            "Builder",
            CrewBotRole::Builder,
            "alpha-model",
            false,
        )],
    );
    w.core
        .save_crew_bot_selection(
            None,
            "builder",
            Some(&record("alpha-lead", Some("medium"), &[])),
        )
        .unwrap();
    let started = w
        .core
        .crew_start_from_brief(
            &CrewTaskFromBrief {
                project,
                goal: "Fix the flaky test.".into(),
                brief: "Make it reliable.".into(),
                plan_step: None,
                evidence: None,
                profile: None,
                ack_grants: Vec::new(),
                seen_revision: None,
            },
            "user",
        )
        .await
        .unwrap();
    w.until_state(&started.task_id, "passed").await;
    let task = w.core.store.crew_task(&started.task_id).unwrap().unwrap();
    let lead = w.core.store.thread(&task.crew_id).unwrap();
    assert_eq!(lead.model.as_deref(), Some("alpha-lead"));
    assert_eq!(lead.effort.as_deref(), Some("medium"));
    let chosen = selected_worker(&w, &started.task_id);
    assert_eq!(chosen["model"], "alpha-lead", "{chosen}");
    assert_eq!(chosen["effort"], "medium", "{chosen}");
}
