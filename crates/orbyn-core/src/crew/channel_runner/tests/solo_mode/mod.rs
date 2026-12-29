use orbyn_contracts::{BotEffort, CrewThreadMode, RunState, ThreadChannelState, ThreadPostRequest};
use serde_json::json;

use super::{TempDir, add_project_and_thread, cos_binding, stub_core, test_bot, test_profile};
use crate::crew::channel_wake::BotWakeOutcome;

fn tool_names(tools: &[serde_json::Value]) -> Vec<String> {
    tools
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn solo_mode_hides_and_blocks_crew_delegate_and_suppresses_auto_wake_on_switch() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project, parent) =
        add_project_and_thread(&core, &dir, "project", "project", false, "chief", "alpha");

    // 1. Unconfigured profile keeps crew_delegate in tools/list unless explicitly Solo.
    let binding = cos_binding(&project.id, &parent.id, "run-solo-1");
    let unconfigured = tool_names(&core.crew_tool_specs_for_thread(&parent.id, &binding));
    assert!(
        unconfigured.iter().any(|name| name == "crew_delegate"),
        "{unconfigured:?}"
    );

    // 2. Ready profile with default Solo hides crew_delegate and rejects crew_delegate_tool.
    let mut solo_profile = test_profile(&project.id, test_bot(BotEffort::Default));
    solo_profile.default_thread_mode = Some(CrewThreadMode::Solo);
    core.crew_save_project_profile(&project.id, solo_profile)
        .await
        .unwrap();
    assert!(core.is_solo_thread(&parent));
    let solo_tools = tool_names(&core.crew_tool_specs_for_thread(&parent.id, &binding));
    assert!(
        !solo_tools.iter().any(|name| name == "crew_delegate"),
        "{solo_tools:?}"
    );
    let err = core
        .crew_delegate_tool(&binding, &json!({ "bot": "builder", "prompt": "do work" }))
        .await
        .expect_err("parallel=false crew_delegate must be rejected in Solo mode");
    assert!(err.message.contains("Solo mode"), "{err:?}");
    let err_parallel = core
        .crew_delegate_tool(
            &binding,
            &json!({ "bot": "builder", "prompt": "do work", "parallel": true }),
        )
        .await
        .expect_err("parallel=true crew_delegate must be rejected in Solo mode");
    assert!(
        err_parallel.message.contains("Solo mode"),
        "{err_parallel:?}"
    );

    // 3. Ready Team thread switched mid-thread to Solo hides crew_delegate, blocks calls,
    //    and suppresses auto-wake <crew-bot-results> turns while persisting wake state.
    let mut team_profile = test_profile(&project.id, test_bot(BotEffort::Default));
    team_profile.default_thread_mode = Some(CrewThreadMode::Team);
    core.crew_save_project_profile(&project.id, team_profile)
        .await
        .unwrap();
    assert!(!core.is_solo_thread(&parent));
    assert!(
        tool_names(&core.crew_tool_specs_for_thread(&parent.id, &binding))
            .iter()
            .any(|name| name == "crew_delegate")
    );

    // A side chat is Solo while its parent keeps the project's Ready Team profile.
    let side = core.store.create_side_chat(&parent, "Side chat").unwrap();
    assert!(core.chief_of_staff_context(&parent).is_some());
    let side_binding = cos_binding(&project.id, &side.id, "run-side-1");
    assert!(core.is_solo_thread(&side));
    assert!(core.chief_of_staff_context(&side).is_none());
    assert!(
        !tool_names(&core.crew_tool_specs_for_thread(&side.id, &side_binding))
            .iter()
            .any(|name| name == "crew_delegate")
    );
    let err = core
        .crew_delegate_tool(
            &side_binding,
            &json!({ "bot": "builder", "prompt": "review" }),
        )
        .await
        .expect_err("a side chat must not delegate to the project crew");
    assert!(err.message.contains("Solo mode"), "{err:?}");

    {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake
            .register_delegation(&parent.id, "run-team-1", "task-1");
        reg.wake
            .on_parent_run_ended(&parent.id, "run-team-1", RunState::Completed, 20);
    }

    let post = ThreadPostRequest {
        project_id: project.id.clone(),
        text: "stay solo".into(),
        mode: Some(CrewThreadMode::Solo),
        reply_to_task_id: None,
        run_solo_once: false,
        estimated_files: None,
        requires_new_test: false,
        target_bot_id: None,
    };
    let decision = core
        .crew_post_thread_channel(&parent.id, &post)
        .await
        .unwrap();
    assert_eq!(decision.state, ThreadChannelState::CoSDirect);
    assert!(core.is_solo_thread(&parent));
    assert!(
        !tool_names(&core.crew_tool_specs_for_thread(&parent.id, &binding))
            .iter()
            .any(|name| name == "crew_delegate")
    );
    let err_after_switch = core
        .crew_delegate_tool(&binding, &json!({ "bot": "builder", "prompt": "do work" }))
        .await
        .expect_err("crew_delegate must be rejected after switching thread to Solo");
    assert!(
        err_after_switch.message.contains("Solo mode"),
        "{err_after_switch:?}"
    );

    let transition = {
        let mut reg = core.crew.channel_runs.lock().unwrap();
        reg.wake.on_bot_settled(
            &parent.id,
            BotWakeOutcome {
                review_notice: None,
                bot_id: "builder".into(),
                bot_name: "Builder".into(),
                task_id: "task-1".into(),
                status: "Done".into(),
                summary: Some("finished work".into()),
                error: None,
            },
            20,
        )
    };
    assert!(transition.ready.is_some());
    core.enqueue_cos_wake_if_ready(&parent.id, transition);

    assert!(
        core.store.list_queue(&parent.id).unwrap().is_empty(),
        "Solo switch must suppress <crew-bot-results> auto-wake enqueue"
    );
    assert!(
        core.store.thread(&parent.id).unwrap().active_run.is_none(),
        "Solo switch must not start an auto-wake run"
    );
    assert!(
        !core
            .crew
            .channel_runs
            .lock()
            .unwrap()
            .wake
            .has_pending_batches(&parent.id),
        "wake state must still settle and persist"
    );

    core.runs.shutdown().await;
}

#[tokio::test]
async fn a_reviewed_solo_run_stays_solo_after_the_channel_switches_to_team() {
    let dir = TempDir::new();
    let core = stub_core(&dir, Vec::new());
    let (project, parent) =
        add_project_and_thread(&core, &dir, "project", "project", false, "chief", "alpha");
    let mut profile = test_profile(&project.id, test_bot(BotEffort::Default));
    profile.default_thread_mode = Some(CrewThreadMode::Team);
    core.crew_save_project_profile(&project.id, profile)
        .await
        .unwrap();
    core.store
        .set_crew_thread_mode(&parent.id, CrewThreadMode::Solo)
        .unwrap();
    let attempt = crate::SendAttempt::new("one", "runs", &"ask")
        .unwrap()
        .expecting(
            CrewThreadMode::Solo,
            crate::store::ChannelMode {
                enabled: true,
                live: None,
            },
        )
        .unwrap();
    let (run, _) = core
        .store
        .admit_prepared_once(
            crate::store::Admission {
                thread_id: &parent.id,
                prompt: "ask",
                actor: "user",
            },
            &[],
            None,
            Some(&attempt),
        )
        .unwrap();
    let post = ThreadPostRequest {
        project_id: project.id.clone(),
        text: "switch".into(),
        mode: Some(CrewThreadMode::Team),
        reply_to_task_id: None,
        run_solo_once: false,
        estimated_files: None,
        requires_new_test: false,
        target_bot_id: None,
    };
    core.crew_post_thread_channel(&parent.id, &post)
        .await
        .unwrap();
    assert_eq!(
        core.crew.channels.thread_mode(&parent.id),
        Some(CrewThreadMode::Team)
    );
    assert!(core.is_solo_thread(&parent));
    assert!(core.chief_of_staff_context(&parent).is_none());
    let binding = cos_binding(&project.id, &parent.id, &run.id);
    assert!(
        !tool_names(&core.crew_tool_specs_for_thread(&parent.id, &binding))
            .iter()
            .any(|name| name == "crew_delegate")
    );
    core.store
        .finish_run(&run.id, RunState::Failed, Some("done"))
        .unwrap();
    assert!(!core.is_solo_thread(&parent));
    assert!(core.chief_of_staff_context(&parent).is_some());
}
