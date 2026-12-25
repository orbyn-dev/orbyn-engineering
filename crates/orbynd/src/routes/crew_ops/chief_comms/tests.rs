//! HTTP tests for `PUT /api/crew/threads/{id}/comms-mode` and Chief communication mode
//! snapshots on `GET /api/crew/threads/{id}/bots`.

use orbyn_contracts::{
    BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, CrewId, CrewMember, CrewThreadMode,
    CrewTimestamp, CrewToken, ProjectCrewProfile, ProjectCrewProfileState,
};
use orbyn_core::crew::Stamper;
use orbyn_core::crew::fixtures::{self, ThreadSeed};
use orbyn_core::store::NewThread;
use serde_json::{Value, json};

use super::fixture;

async fn call(
    served: &fixture::Served,
    method: &str,
    path: &str,
    body: Option<Value>,
    key: bool,
) -> (u16, Value) {
    served
        .call_as(
            method,
            path,
            body,
            Some("token"),
            key.then_some("person-key"),
        )
        .await
}

async fn put(served: &fixture::Served, path: &str, body: Value, key: bool) -> (u16, Value) {
    call(served, "PUT", path, Some(body), key).await
}

fn attach_formal_worker(served: &fixture::Served, lead_id: &str, worker_id: &str) {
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
    let task = served
        .core
        .store
        .create_crew_task(&brief, &key, "run-worker-seed")
        .unwrap();
    served
        .core
        .store
        .add_crew_run(&task.id, lead_id, "builder")
        .unwrap();
    served
        .core
        .store
        .set_crew_worker(&task.id, worker_id, "/chief-comms-proj", None)
        .unwrap();
}

#[tokio::test]
async fn put_thread_chief_comms_mode_enforces_person_key_audits_and_round_trips() {
    let served = fixture::serve_crew_with(
        "orbynd-chief-comms",
        true,
        false,
        fixture::person_access("person-key"),
    );
    let project = fixtures::add_project(&served.core, "/chief-comms-proj");
    served.core.store.trust_project(&project, "tester").unwrap();

    let builder = CrewBotConfig {
        id: "builder".into(),
        name: "Builder".into(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Squircle,
        face_color: "#4F8EF7".into(),
        provider: "claude".into(),
        model: "default".into(),
        effort: BotEffort::Default,
        ..Default::default()
    };
    let profile = ProjectCrewProfile {
        state: ProjectCrewProfileState::Ready,
        default_thread_mode: Some(CrewThreadMode::Team),
        roster: vec![builder],
        ..ProjectCrewProfile::unconfigured(&project)
    };
    served
        .core
        .store
        .save_project_crew_profile(&profile, "tester")
        .unwrap();

    let thread = fixtures::thread(
        &served.core,
        ThreadSeed::new(&project, "Chief", "claude", "/chief-comms-proj"),
    );
    let route = format!("/api/crew/threads/{}/comms-mode", thread.id);
    let bots_route = format!("/api/crew/threads/{}/bots", thread.id);

    assert_eq!(
        put(&served, &route, json!({"mode": "tool_only"}), false)
            .await
            .0,
        403
    );
    assert_eq!(
        put(
            &served,
            &route,
            json!({"mode": "tool_only", "bogus": true}),
            true
        )
        .await
        .0,
        400
    );
    assert_eq!(
        put(
            &served,
            "/api/crew/threads/no-such-thread/comms-mode",
            json!({"mode": "tool_only"}),
            true
        )
        .await
        .0,
        404
    );

    let subagent = served
        .core
        .store
        .create_thread(NewThread {
            project_id: project.clone(),
            title: "Subagent".into(),
            engine: "claude".into(),
            model: None,
            cwd: "/chief-comms-proj".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(thread.id.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let sub_route = format!("/api/crew/threads/{}/comms-mode", subagent.id);
    assert_eq!(
        put(&served, &sub_route, json!({"mode": "tool_only"}), true)
            .await
            .0,
        400
    );

    let worker = fixtures::thread(
        &served.core,
        ThreadSeed::new(&project, "Worker", "claude", "/chief-comms-proj"),
    );
    attach_formal_worker(&served, &thread.id, &worker.id);
    let worker_route = format!("/api/crew/threads/{}/comms-mode", worker.id);
    assert_eq!(
        put(&served, &worker_route, json!({"mode": "tool_only"}), true)
            .await
            .0,
        400
    );

    let (status, body) = put(&served, &route, json!({"mode": "tool_only"}), true).await;
    assert_eq!(status, 200);
    assert_eq!(body["chief_comms_mode"], "tool_only");
    assert_eq!(body["effective_chief_comms_mode"], "tool_only");
    assert!(body.get("chief_comms_downgrade_reason").is_none());

    let (status, bots_body) = call(&served, "GET", &bots_route, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(bots_body["chief_comms_mode"], "tool_only");
    assert_eq!(bots_body["effective_chief_comms_mode"], "tool_only");

    let (status, body) = put(&served, &route, json!({"mode": null}), true).await;
    assert_eq!(status, 200);
    assert!(body.get("chief_comms_mode").is_none());
    assert_eq!(body["effective_chief_comms_mode"], "standard");

    let audits = served
        .core
        .store
        .list_audit_by_action("crew.chief_comms.mode_changed", Some(&thread.id), 10)
        .unwrap();
    assert_eq!(audits.len(), 2);
    assert_eq!(audits[0].detail["previous_mode"], json!("tool_only"));
    assert_eq!(audits[0].detail["new_mode"], json!(null));
    assert_eq!(audits[1].detail["previous_mode"], json!(null));
    assert_eq!(audits[1].detail["new_mode"], json!("tool_only"));

    let (status, body) = put(
        &served,
        "/api/crew/settings",
        json!({
            "default_thread_mode": "team",
            "auto_setup_new_projects": true,
            "bot_animations": "full",
            "default_roster": [],
            "max_parallel_bots": 4,
            "turn_budget": 20,
            "cleanup_worktrees": true,
            "chief_comms_mode": "tool_only"
        }),
        true,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["chief_comms_mode"], "tool_only");
}
