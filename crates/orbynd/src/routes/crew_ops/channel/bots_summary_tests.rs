use orbyn_core::crew::fixtures;
use serde_json::json;

use super::{fixture, serve};

#[tokio::test]
async fn bots_summary_batches_deduplicates_bounds_and_enforces_gates() {
    let served = serve(false);
    let project = fixtures::add_project(&served.core, &served.dir.to_string_lossy());
    let thread_a = fixtures::thread(
        &served.core,
        fixtures::ThreadSeed {
            project_id: &project,
            title: "Thread A",
            engine: "claude",
            cwd: &served.dir.to_string_lossy(),
            worktree: None,
            parent_thread_id: None,
        },
    );
    let thread_b = fixtures::thread(
        &served.core,
        fixtures::ThreadSeed {
            project_id: &project,
            title: "Thread B",
            engine: "claude",
            cwd: &served.dir.to_string_lossy(),
            worktree: None,
            parent_thread_id: None,
        },
    );

    let builder = orbyn_contracts::CrewBotConfig {
        id: "builder".to_owned(),
        name: "Builder".to_owned(),
        role: orbyn_contracts::CrewBotRole::Builder,
        face_shape: orbyn_contracts::BotFaceShape::Pill,
        face_style: Default::default(),
        face_color: "#2563EB".to_owned(),
        provider: "claude".to_owned(),
        model: "default".to_owned(),
        effort: orbyn_contracts::BotEffort::High,
        worktree_isolated: false,
        enabled: true,
        skill_profile: None,
    };
    let profile = orbyn_contracts::ProjectCrewProfile {
        project_id: project.clone(),
        state: orbyn_contracts::ProjectCrewProfileState::Ready,
        stale_reasons: Vec::new(),
        default_thread_mode: Some(orbyn_contracts::CrewThreadMode::Team),
        chief_comms_mode: None,
        work_mode: orbyn_contracts::CrewWorkMode::Isolated,
        roster: vec![builder.clone()],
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
    };
    served
        .core
        .dispatch_bot_delegation_for_test(&thread_a.id, &profile, &builder, "build feature a")
        .unwrap();

    // Empty / omitted ids returns empty threads map.
    let (status, empty_body) = served
        .call_person("GET", "/api/crew/threads/bots-summary", None, false)
        .await;
    assert_eq!(status, 200, "{empty_body}");
    assert_eq!(empty_body["threads"], json!({}));

    let (status, blank_body) = served
        .call_person(
            "GET",
            "/api/crew/threads/bots-summary?ids=%20,%20",
            None,
            false,
        )
        .await;
    assert_eq!(status, 200, "{blank_body}");
    assert_eq!(blank_body["threads"], json!({}));

    // Multi-thread fetch matches single-thread GET /bots, deduplicates repeated IDs, and handles missing IDs.
    let (_, single_a) = served
        .call_person(
            "GET",
            &format!("/api/crew/threads/{}/bots", thread_a.id),
            None,
            false,
        )
        .await;
    let (_, single_b) = served
        .call_person(
            "GET",
            &format!("/api/crew/threads/{}/bots", thread_b.id),
            None,
            false,
        )
        .await;
    let query = format!(
        "/api/crew/threads/bots-summary?ids={},{},{},missing-thread",
        thread_a.id, thread_b.id, thread_a.id
    );
    let (status, summary_body) = served.call_person("GET", &query, None, false).await;
    assert_eq!(status, 200, "{summary_body}");
    assert_eq!(summary_body["threads"][&thread_a.id], single_a);
    assert_eq!(summary_body["threads"][&thread_b.id], single_b);
    assert!(summary_body["threads"]["missing-thread"].is_object());
    assert_eq!(summary_body["threads"].as_object().unwrap().len(), 3);

    // Over-limit (> 50 unique IDs) -> 400 invalid_input.
    let over_limit = (0..51)
        .map(|i| format!("th-{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let (status, err_body) = served
        .call_person(
            "GET",
            &format!("/api/crew/threads/bots-summary?ids={over_limit}"),
            None,
            false,
        )
        .await;
    assert_eq!(status, 400, "{err_body}");
    assert_eq!(err_body["code"], "invalid_input", "{err_body}");

    // Unauthenticated -> 401.
    let (status, _) = served
        .call_as(
            "GET",
            "/api/crew/threads/bots-summary?ids=t1",
            None,
            None,
            None,
        )
        .await;
    assert_eq!(status, 401);

    // Remote viewer -> 200 (read-only local class).
    let remote = serve(true);
    let (status, remote_body) = remote
        .call_person("GET", "/api/crew/threads/bots-summary?ids=t1", None, false)
        .await;
    assert_eq!(status, 200, "{remote_body}");

    // Preview flag off -> 404 (hidden like every Crew route).
    let preview_off = fixture::serve_crew_with(
        "orbynd-crew-channel-off",
        false,
        false,
        fixture::person_access("person-key"),
    );
    let (status, _) = preview_off
        .call_as(
            "GET",
            "/api/crew/threads/bots-summary?ids=t1",
            None,
            Some("token"),
            None,
        )
        .await;
    assert_eq!(status, 404);
}
