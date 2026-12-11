use super::args::{CAPABILITY_ENV, run_env, session_cwd_in};
use super::catalog::{documented_catalog, read_control};
use super::events::{StreamMapper, on_user, rejected_limit};
use super::mcp::init_tools;
use super::plan::task_content;
use super::settings::{GUARDED_TOOLS, MAX_AGENTS, launch_settings, library_agents, run_settings};
use super::*;
use crate::agents::driver::{CLAUDE_APPROVE_TOOL, EngineOutcome, RunKind, proposed_plan_events};
use crate::agents::selection::FAST_MODE;
use orbyn_contracts::{AgUiEvent, ThreadUsage};

fn launch_frame() -> Value {
    json!({
        "type": "user",
        "message": { "content": [{ "type": "tool_result", "tool_use_id": "wf" }] },
        "tool_use_result": { "status": "async_launched", "taskId": "t1",
            "taskType": "local_workflow", "workflowName": "probe" },
    })
}

#[test]
fn a_workflow_holds_a_completed_turn_but_not_a_failed_one() {
    let mut mapper = StreamMapper::default();
    mapper.on_frame(&launch_frame());
    assert!(
        mapper
            .workflows
            .stop_request("wf")
            .unwrap()
            .contains("\"task_id\":\"t1\"")
    );
    mapper.on_frame(&json!({ "type": "result", "subtype": "success" }));
    assert!(mapper.outcome.is_none());
    assert!(!mapper.waiting_on_hold());
    mapper.on_frame(&json!({ "type": "system", "subtype": "task_notification",
        "task_id": "t1", "status": "stopped" }));
    assert!(mapper.waiting_on_hold());
    assert!(mapper.workflows.stop_request("wf").is_none());

    let mut failed = StreamMapper::default();
    failed.on_frame(&launch_frame());
    failed.on_frame(
        &json!({ "type": "result", "subtype": "error_during_execution",
        "is_error": true, "errors": ["boom"] }),
    );
    assert_eq!(failed.outcome, Some(EngineOutcome::Failed("boom".into())));
}

fn started(task: &str, kind: &str) -> Value {
    json!({ "type": "system", "subtype": "task_started", "task_id": task,
        "task_type": kind, "description": "probe" })
}

fn echo(uuid: &str) -> Value {
    json!({ "type": "user", "uuid": uuid, "isReplay": true,
        "message": { "role": "user", "content": "hello" } })
}

fn said(text: &str) -> Value {
    json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] } })
}

fn done() -> Value {
    json!({ "type": "result", "subtype": "success", "is_error": false })
}

#[test]
fn a_held_agent_that_never_notifies_is_reported_stopped_with_the_caps_reason() {
    let mut mapper = StreamMapper::default();
    mapper.on_frame(&started("a1", "local_agent"));
    mapper.on_frame(&done());
    assert!(
        mapper.held.is_some(),
        "the finished turn waits for the agent"
    );
    assert!(!mapper.waiting_on_hold(), "the agent is still running");
    // The idle cap ends the hold; the work that never notified is said to have stopped, and why.
    let ended = mapper.end_background("idle");
    assert!(
        matches!(&ended[..], [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "background.stopped"
                && value["taskId"] == "a1"
                && value["reason"] == "idle"),
        "{ended:?}"
    );
}

#[test]
fn a_background_shell_does_not_hold_the_run_and_is_reported_stopped() {
    let mut mapper = StreamMapper::default();
    mapper.on_frame(&started("b1", "local_bash"));
    mapper.on_frame(&done());
    assert_eq!(mapper.outcome, Some(EngineOutcome::Completed));
    let ended = mapper.end_background("turn ended");
    assert!(
        matches!(&ended[..], [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "background.stopped" && value["taskId"] == "b1")
    );
    assert!(mapper.end_background("turn ended").is_empty());
}

#[test]
fn a_workflow_is_never_reported_as_a_background_stop() {
    let mut mapper = StreamMapper::default();
    mapper.on_frame(&started("w1", "local_workflow"));
    mapper.on_frame(&launch_frame());
    mapper.on_frame(&started("b1", "local_bash"));
    mapper.on_frame(&done());
    let ended = mapper.end_background("turn ended");
    assert!(
        matches!(&ended[..], [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "background.stopped" && value["taskId"] == "b1"),
        "only the shell is reported; the workflow keeps its own state"
    );
}

#[test]
fn a_turn_the_engine_started_for_its_own_work_does_not_end_the_run() {
    let mut mapper = StreamMapper::answering("mine");
    // The CLI ran a turn for a task notification before reaching the prompt.
    mapper.on_frame(&said("the old agent finished"));
    mapper.on_frame(&done());
    assert!(mapper.outcome.is_none());
    // The prompt's turn has not begun: after the grace the run ends on this result, not never.
    assert!(mapper.waiting_on_hold());
    mapper.on_frame(&echo("someone-else"));
    mapper.on_frame(&said("a second leftover"));
    mapper.on_frame(&done());
    assert!(
        mapper.outcome.is_none(),
        "another message's echo is not ours"
    );
    mapper.on_frame(&echo("mine"));
    assert!(
        !mapper.waiting_on_hold(),
        "the echo means the prompt's turn began; a slow first token must not end the run"
    );
    mapper.on_frame(&said("here is your answer"));
    mapper.on_frame(&done());
    assert_eq!(mapper.outcome, Some(EngineOutcome::Completed));
}

#[test]
fn a_cli_that_gave_no_notice_of_a_leftover_turn_has_nothing_wrapped() {
    // No notification came, so nothing says these words are not the prompt's: they count.
    let mut mapper = StreamMapper::answering("mine");
    let events = mapper.on_frame(&said("hello"));
    assert!(
        !events.is_empty()
            && !events
                .iter()
                .any(|event| matches!(event, EngineEvent::Leftover(_)))
    );
}

#[test]
fn a_leftover_turn_that_fails_before_streaming_does_not_fail_the_prompt() {
    let mut mapper = StreamMapper::answering("mine");
    mapper.on_frame(&json!({ "type": "system", "subtype": "task_notification",
        "task_id": "a1", "status": "completed" }));
    mapper.on_frame(
        &json!({ "type": "result", "subtype": "error_during_execution",
        "is_error": true, "errors": ["overloaded"] }),
    );
    assert!(mapper.outcome.is_none());
}

#[test]
fn a_foreground_agent_does_not_hold_the_run() {
    let mut mapper = StreamMapper::default();
    mapper.on_frame(
        &json!({ "type": "system", "subtype": "task_started", "task_id": "f1",
        "task_type": "local_agent", "is_backgrounded": false }),
    );
    mapper.on_frame(&done());
    assert_eq!(mapper.outcome, Some(EngineOutcome::Completed));
}

#[test]
fn a_failed_leftover_turn_does_not_fail_the_prompt() {
    let failure = json!({ "type": "result", "subtype": "error_during_execution",
        "is_error": true, "errors": ["leftover failed"] });
    let mut mapper = StreamMapper::answering("mine");
    mapper.on_frame(&said("working on the old notification"));
    mapper.on_frame(&failure);
    assert!(mapper.outcome.is_none());
    // A failure before any turn began (a lost session, a missing login) is the run's.
    let mut early = StreamMapper::answering("mine");
    early.on_frame(&failure);
    assert!(matches!(early.outcome, Some(EngineOutcome::Failed(_))));
}

#[test]
fn a_refused_stop_is_shown_and_other_replies_are_not() {
    let refused = json!({ "type": "control_response", "response": {
        "subtype": "error", "request_id": "orbyn-stop-wf", "error": "no" } });
    let events = StreamMapper::default().on_frame(&refused);
    assert!(
        matches!(&events[..], [EngineEvent::Agui(AgUiEvent::Custom { name, .. })]
        if name == "workflow.stop_failed")
    );
    let other = json!({ "type": "control_response", "response": {
        "subtype": "error", "request_id": "orbyn-usage" } });
    assert!(StreamMapper::default().on_frame(&other).is_empty());
}

#[test]
fn tool_result_outcomes_preserve_unknown_flags() {
    let frame = json!({ "message": { "content": [
        { "type": "tool_result", "tool_use_id": "ok" },
        { "type": "tool_result", "tool_use_id": "bad", "is_error": true },
        { "type": "tool_result", "tool_use_id": "unknown", "is_error": "unknown" }
    ] } });
    let outcomes: Vec<_> = on_user(&frame)
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "tool.outcome" => {
                Some(value)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        outcomes,
        vec![
            json!({"toolCallId":"ok","outcome":"success"}),
            json!({"toolCallId":"bad","outcome":"failure"})
        ]
    );
}

use std::path::PathBuf;

#[tokio::test]
async fn control_replies_match_ids_and_bound_untrusted_frames() {
    let wire = format!(
        "{}\n{}\n",
        json!({ "type": "control_response", "response": {
        "subtype": "success", "request_id": "other", "response": { "account": "PRIVATE-MARKER" } } }),
        json!({ "type": "control_response", "response": { "subtype": "success", "request_id": USAGE_ID,
            "response": { "rate_limits_available": false } } })
    );
    let mut stream = FramedRead::new(
        wire.as_bytes(),
        LinesCodec::new_with_max_length(MAX_INITIALIZE_BYTES),
    );
    assert_eq!(
        read_control(&mut stream, USAGE_ID).await.unwrap(),
        json!({ "rate_limits_available": false })
    );
    let oversized = vec![b'x'; MAX_INITIALIZE_BYTES + 1];
    let mut stream = FramedRead::new(
        oversized.as_slice(),
        LinesCodec::new_with_max_length(MAX_INITIALIZE_BYTES),
    );
    assert!(read_control(&mut stream, USAGE_ID).await.is_err());
    let error = format!(
        "{}\n",
        json!({ "type": "control_response", "response": {
        "subtype": "error", "request_id": USAGE_ID, "error": "PRIVATE-MARKER" } })
    );
    let mut stream = FramedRead::new(
        error.as_bytes(),
        LinesCodec::new_with_max_length(MAX_INITIALIZE_BYTES),
    );
    assert!(
        !read_control(&mut stream, USAGE_ID)
            .await
            .unwrap_err()
            .to_string()
            .contains("PRIVATE-MARKER")
    );
}

#[test]
fn quota_events_only_reject_the_turn_when_the_cli_says_rejected() {
    assert!(
        rejected_limit(&json!({ "rate_limit_info": { "status": "allowed", "utilization": 0.8 } }))
            .is_none()
    );
    assert!(matches!(
        rejected_limit(
            &json!({ "rate_limit_info": { "status": "rejected", "resetsAt": 1800000000 } })
        ),
        Some(EngineEvent::Limited {
            resets_at: Some(1800000000)
        })
    ));
}

fn spec() -> RunSpec {
    RunSpec {
        run_id: "r".into(),
        thread_id: "t".into(),
        cwd: PathBuf::from("/workspace/repo/app"),
        checkout: PathBuf::from("/workspace/repo/app"),
        library: PathBuf::from("/workspace"),
        local_skills: None,
        prompt: "hello".into(),
        user_prompt: "hello".into(),
        context: String::new(),
        kind: RunKind::Turn,
        mode: orbyn_contracts::PermissionMode::Supervised,
        model: Some("sonnet".into()),
        effort: None,
        options: std::collections::BTreeMap::new(),
        resume: Some("sess".into()),
        mcp_url: Some("http://127.0.0.1:1/mcp/x".into()),
        run_dir: PathBuf::from("/run"),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
    }
}

fn tool_frame(id: &str, name: &str, input: Value) -> Value {
    json!({
        "type": "assistant",
        "parent_tool_use_id": null,
        "message": { "content": [
            { "type": "tool_use", "id": id, "name": name, "input": input },
        ]},
    })
}

fn agui(events: Vec<EngineEvent>) -> Vec<AgUiEvent> {
    events
        .into_iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(event) => Some(event),
            _ => None,
        })
        .collect()
}

#[test]
fn a_todo_list_becomes_plan_steps_even_with_partials_on() {
    let mut mapper = StreamMapper {
        saw_partials: true,
        ..StreamMapper::default()
    };
    let frame = tool_frame(
        "t1",
        "TodoWrite",
        json!({ "todos": [
            { "content": "Read", "status": "completed", "activeForm": "Reading" },
            { "content": "Write", "status": "in_progress" },
            { "content": "Check" },
        ]}),
    );
    let events = agui(mapper.on_frame(&frame));
    let [
        AgUiEvent::ActivitySnapshot {
            activity_type,
            content,
            ..
        },
    ] = &events[..]
    else {
        panic!("{events:?}");
    };
    assert_eq!(activity_type, "plan");
    assert_eq!(content["steps"][0]["title"], "Read");
    assert_eq!(content["steps"][1]["status"], "in_progress");
    assert_eq!(content["steps"][2]["status"], "pending");
}

fn plan_snapshot(events: Vec<AgUiEvent>) -> Value {
    events
        .into_iter()
        .find_map(|event| match event {
            AgUiEvent::ActivitySnapshot {
                activity_type,
                content,
                ..
            } if activity_type == "plan" => Some(content),
            _ => None,
        })
        .expect("plan snapshot")
}

fn task_result(tool: &str, result: Value) -> Value {
    json!({
        "type": "user",
        "parent_tool_use_id": null,
        "message": { "content": [
            { "type": "tool_result", "tool_use_id": tool, "content": "done" },
        ]},
        "tool_use_result": result,
    })
}

/// Modern task tools report state in their result, and each change replaces
/// the plan activity's steps.
#[test]
fn modern_task_tools_feed_the_plan_activity() {
    let mut mapper = StreamMapper {
        saw_partials: true,
        ..StreamMapper::default()
    };
    let created = mapper.on_frame(&tool_frame(
        "c1",
        "TaskCreate",
        json!({ "subject": "alpha", "description": "first" }),
    ));
    assert!(agui(created).is_empty(), "the call waits for its result");
    let steps = plan_snapshot(agui(mapper.on_frame(&task_result(
        "c1",
        json!({ "task": { "id": "1", "subject": "alpha" } }),
    ))));
    assert_eq!(
        steps["steps"],
        json!([{ "title": "alpha", "status": "pending" }])
    );

    mapper.on_frame(&tool_frame(
        "u2",
        "TaskUpdate",
        json!({ "taskId": "1", "status": "in_progress" }),
    ));
    let steps = plan_snapshot(agui(mapper.on_frame(&task_result(
        "u2",
        json!({ "success": true, "taskId": "1" }),
    ))));
    assert_eq!(steps["steps"][0]["status"], "running");

    mapper.on_frame(&tool_frame("l1", "TaskList", json!({})));
    let steps = plan_snapshot(agui(mapper.on_frame(&task_result(
        "l1",
        json!({ "tasks": [
            { "id": "1", "subject": "alpha", "status": "completed" },
            { "id": "2", "subject": "beta", "status": "in_progress" },
        ]}),
    ))));
    assert_eq!(
        steps["steps"],
        json!([
            { "title": "alpha", "status": "completed" },
            { "title": "beta", "status": "running" },
        ])
    );

    mapper.on_frame(&tool_frame(
        "d1",
        "TaskUpdate",
        json!({ "taskId": "1", "status": "deleted" }),
    ));
    let steps = plan_snapshot(agui(mapper.on_frame(&task_result(
        "d1",
        json!({ "success": true, "taskId": "1" }),
    ))));
    assert_eq!(
        steps["steps"],
        json!([{ "title": "beta", "status": "running" }])
    );
}

#[test]
fn failed_task_updates_preserve_the_plan_and_failure_outcome() {
    for status in ["completed", "deleted"] {
        let mut mapper = StreamMapper::default();
        mapper.on_frame(&tool_frame(
            "create",
            "TaskCreate",
            json!({ "subject": "alpha" }),
        ));
        mapper.on_frame(&task_result(
            "create",
            json!({ "task": { "id": "1", "subject": "alpha" } }),
        ));
        mapper.on_frame(&tool_frame(
            "update",
            "TaskUpdate",
            json!({ "taskId": "1", "status": status }),
        ));
        let events = agui(mapper.on_frame(&json!({
            "type": "user",
            "message": { "content": [{ "type": "tool_result", "tool_use_id": "update", "is_error": true }] },
        })));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, AgUiEvent::ActivitySnapshot { .. })),
            "failed {status} changed the plan"
        );
        assert_eq!(
            task_content(&mapper.tasks),
            json!({ "steps": [{ "title": "alpha", "status": "pending" }] })
        );
        assert!(events.iter().any(|event| matches!(event, AgUiEvent::Custom { name, value } if name == "tool.outcome" && value == &json!({ "toolCallId": "update", "outcome": "failure" }))));
        assert!(mapper.task_calls.is_empty());
    }
}

/// A subagent reports the created task as text, not as a structured result.
#[test]
fn a_text_only_task_create_still_becomes_a_step() {
    let mut mapper = StreamMapper::default();
    mapper.on_frame(&tool_frame(
        "c1",
        "TaskCreate",
        json!({ "subject": "from input" }),
    ));
    let frame = json!({
        "type": "user",
        "parent_tool_use_id": null,
        "message": { "content": [
            { "type": "tool_result", "tool_use_id": "c1",
              "content": "Task #7 created successfully: gamma" },
        ]},
    });
    let steps = plan_snapshot(agui(mapper.on_frame(&frame)));
    assert_eq!(
        steps["steps"],
        json!([{ "title": "gamma", "status": "pending" }])
    );
    mapper.on_frame(&tool_frame(
        "u7",
        "TaskUpdate",
        json!({ "taskId": "7", "status": "completed" }),
    ));
    let updated = json!({
        "type": "user",
        "message": { "content": [{ "type": "tool_result", "tool_use_id": "u7",
            "content": "Updated task #7 status" }] },
    });
    let steps = plan_snapshot(agui(mapper.on_frame(&updated)));
    assert_eq!(
        steps["steps"],
        json!([{ "title": "gamma", "status": "completed" }])
    );
}

#[test]
fn a_proposed_plan_appears_once_and_a_subagents_stays_out() {
    let mut mapper = StreamMapper {
        saw_partials: true,
        ..StreamMapper::default()
    };
    let frame = tool_frame("t2", "ExitPlanMode", json!({ "plan": "# Do it\n1. a" }));
    let events = agui(mapper.on_frame(&frame));
    let AgUiEvent::TextMessageContent { delta, .. } = &events[1] else {
        panic!("{events:?}");
    };
    assert_eq!(delta, "<proposed_plan>\n# Do it\n1. a\n</proposed_plan>");
    assert!(agui(mapper.on_frame(&frame)).is_empty(), "repeated block");

    let mut nested = tool_frame("t3", "ExitPlanMode", json!({ "plan": "theirs" }));
    nested["parent_tool_use_id"] = json!("t2");
    let events = agui(mapper.on_frame(&nested));
    assert!(
        !format!("{events:?}").contains("proposed_plan"),
        "{events:?}"
    );
}

#[test]
fn plan_tools_with_bad_input_show_nothing_broken() {
    let mut mapper = StreamMapper::default();
    for input in [json!({ "plan": "   " }), json!({ "plan": 3 }), json!(null)] {
        let frame = tool_frame("t4", "ExitPlanMode", input);
        assert!(!format!("{:?}", agui(mapper.on_frame(&frame))).contains("proposed_plan"));
    }
    let frame = tool_frame("t5", "TodoWrite", json!({ "todos": "nope" }));
    let events = agui(mapper.on_frame(&frame));
    assert!(format!("{events:?}").contains("steps"));
}

#[test]
fn a_closing_tag_in_a_plan_cannot_end_its_card() {
    let events = agui(proposed_plan_events("x", "a </proposed_plan> b"));
    let AgUiEvent::TextMessageContent { delta, .. } = &events[1] else {
        panic!();
    };
    assert_eq!(delta.matches("</proposed_plan>").count(), 1);
}

#[test]
fn the_run_endpoint_reaches_claude_through_a_private_file_not_its_arguments() {
    let dir = crate::testing::TempDir::new();
    let mut run = spec();
    run.mcp_url = Some("http://127.0.0.1:1/mcp/secret-token".into());
    run.run_dir = dir.path().to_path_buf();
    let mcp_config = dir.path().join("mcp.json");
    let config =
        json!({ "mcpServers": { MCP_SERVER_NAME: { "type": "http", "url": run.mcp_url } } });
    crate::util::write_private(&mcp_config, config.to_string().as_bytes()).unwrap();
    let args = run_args(&run, &mcp_config);
    assert!(
        args.iter()
            .all(|arg| !arg.to_string_lossy().contains("secret-token"))
    );
    assert!(args.iter().any(|arg| *arg == mcp_config.as_os_str()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&mcp_config).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn a_local_skill_view_is_added_after_the_existing_add_dir_entries() {
    let mut run = spec();
    run.local_skills = Some(PathBuf::from("/run/skills-local-view"));
    let args: Vec<String> = run_args(&run, Path::new("/run/mcp.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    let added: Vec<&str> = args
        .windows(2)
        .filter(|pair| pair[0] == "--add-dir")
        .map(|pair| pair[1].as_str())
        .collect();
    assert_eq!(added, ["/workspace", "/run/skills-local-view"]);
    // A run with no local skills gets no extra folder.
    let mut plain = spec();
    plain.local_skills = None;
    let args: Vec<String> = run_args(&plain, Path::new("/run/mcp.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    let added: Vec<&str> = args
        .windows(2)
        .filter(|pair| pair[0] == "--add-dir")
        .map(|pair| pair[1].as_str())
        .collect();
    assert_eq!(added, ["/workspace"]);
}

#[test]
fn capability_reads_cannot_start_servers_or_hooks_and_never_use_bare() {
    let args: Vec<String> = capability_args(Path::new("/p/mcp.json"), Path::new("/p/s.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    for flag in ["--strict-mcp-config", "--no-session-persistence"] {
        assert!(args.iter().any(|arg| arg == flag), "{flag}");
    }
    let after = |flag: &str| {
        let at = args.iter().position(|arg| arg == flag).unwrap();
        args[at + 1].clone()
    };
    assert_eq!(after("--mcp-config"), "/p/mcp.json");
    assert_eq!(after("--settings"), "/p/s.json");
    assert!(!args.iter().any(|arg| arg == "--bare"));
    assert!(CAPABILITY_ENV.contains(&("ENABLE_CLAUDEAI_MCP_SERVERS", "false")));
}

/// The shape of a real 2.1.150 reply, with the account block it also carries.
fn initialize_reply() -> Value {
    json!({
        "models": [
            { "value": "default", "displayName": "Default (recommended)",
              "description": "The default", "supportsEffort": true,
              "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
              "supportsAdaptiveThinking": true, "supportsAutoMode": true },
            { "value": "sonnet", "displayName": "Sonnet", "supportsEffort": true,
              "supportedEffortLevels": ["low", "medium", "high", "max"] },
            { "value": "opus", "displayName": "Opus", "supportsEffort": true,
              "supportedEffortLevels": ["low"], "supportsFastMode": true },
            { "value": "haiku", "displayName": "Haiku", "description": "Fastest" },
        ],
        "commands": [{ "name": "review", "description": "Review a change" }],
        "agents": [{ "name": "Explore", "description": "Search", "model": "haiku" }],
        "available_output_styles": ["default", "Learning"],
        "output_style": "default",
        "account": { "email": "person@example.com", "organization": "Secret Co" },
        "pid": 12,
    })
}

#[test]
fn each_model_keeps_its_own_efforts_and_only_a_supporting_one_offers_speed() {
    let catalog = parse_capabilities(&initialize_reply());
    assert_eq!(catalog.source, "engine");
    assert_eq!(catalog.fallback, None);
    let efforts = |id: &str| -> Vec<String> {
        let model = catalog.models.iter().find(|model| model.id == id).unwrap();
        model
            .options
            .iter()
            .filter(|option| option.id == "effort")
            .flat_map(|option| option.values.iter().map(|value| value.id.clone()))
            .collect()
    };
    assert_eq!(efforts("sonnet"), ["low", "medium", "high", "max"]);
    assert_eq!(efforts("default").len(), 5);
    assert!(efforts("haiku").is_empty());
    assert!(catalog.models[0].is_default);
    let with_fast: Vec<&str> = catalog
        .models
        .iter()
        .filter(|model| model.options.iter().any(|option| option.id == FAST_MODE))
        .map(|model| model.id.as_str())
        .collect();
    assert_eq!(with_fast, ["opus"]);
    assert_eq!(catalog.commands[0].0, "review");
    assert_eq!(catalog.agents[0].name, "Explore");
    assert_eq!(catalog.output_styles, ["default", "Learning"]);
}

/// A real 2.1.150 reply to `initialize`, read logged out from an empty config
/// folder, with its account block and pid removed.
const RECORDED: &str = include_str!("../fixtures/claude-2.1.150-initialize.json");

#[test]
fn a_recorded_reply_parses_as_the_live_one_will() {
    let frame: Value = serde_json::from_str(RECORDED).unwrap();
    assert_eq!(frame["type"], "control_response");
    assert_eq!(frame["response"]["request_id"], INITIALIZE_ID);
    let catalog = parse_capabilities(&frame["response"]["response"]);
    assert!(catalog.models.iter().any(|model| model.is_default));
    let sonnet = catalog
        .models
        .iter()
        .find(|model| model.id == "sonnet")
        .unwrap();
    assert_eq!(sonnet.options[0].id, "effort");
    assert!(!sonnet.options[0].values.is_empty());
    let haiku = catalog
        .models
        .iter()
        .find(|model| model.id == "haiku")
        .unwrap();
    assert!(haiku.options.is_empty());
    assert!(!catalog.output_styles.is_empty());
    assert!(!catalog.agents.is_empty());
}

/// `cargo test -p orbyn-core live_ -- --ignored`. Needs the CLI, spends no usage.
#[tokio::test]
#[ignore = "needs a real Claude Code"]
async fn live_catalog_is_the_engines_own() {
    let catalog = ClaudeDriver::new("claude".into(), Duration::from_secs(1800))
        .models()
        .await
        .unwrap()
        .unwrap();
    assert_eq!(catalog.source, "engine", "{:?}", catalog.fallback);
    assert!(!catalog.models.is_empty());
}

#[test]
fn the_account_block_never_reaches_a_catalog() {
    let catalog = parse_capabilities(&initialize_reply());
    let text = format!("{catalog:?}");
    assert!(!text.contains("person@example.com"), "{text}");
    assert!(!text.contains("Secret Co"), "{text}");
}

#[test]
fn the_stand_in_list_says_it_is_one_and_why() {
    let catalog = documented_catalog("no answer".into());
    assert_eq!(catalog.source, "documented");
    assert_eq!(catalog.fallback.as_deref(), Some("no answer"));
    assert!(catalog.models.iter().any(|model| model.id == "opus"));
}

#[test]
fn speed_goes_through_settings_and_only_when_chosen() {
    let guard = json!({ "disableAllHooks": true, "permissions": { "ask": GUARDED_TOOLS } });
    let with = |extra: Value| {
        let mut merged = guard.as_object().unwrap().clone();
        merged.extend(extra.as_object().unwrap().clone());
        Some(Value::Object(merged))
    };
    let plain = spec();
    assert_eq!(run_settings(&plain, None), Some(guard.clone()));
    let mut fast = spec();
    fast.options.insert(FAST_MODE.into(), "on".into());
    assert_eq!(run_settings(&fast, None), with(json!({ "fastMode": true })));
    assert_eq!(
        run_settings(&fast, Some(300_000)),
        with(json!({ "fastMode": true, "autoCompactWindow": 300_000 }))
    );
    assert_eq!(
        run_settings(&plain, Some(300_000)),
        with(json!({ "autoCompactWindow": 300_000 }))
    );
    let args = run_args(&fast, Path::new("/m"));
    let at = args.iter().position(|arg| arg == "--settings").unwrap();
    assert_eq!(
        args[at + 1],
        Path::new("/run").join("settings.json").as_os_str()
    );
    fast.options.insert(FAST_MODE.into(), "off".into());
    assert_eq!(
        run_settings(&fast, None),
        with(json!({ "fastMode": false }))
    );
}

#[test]
fn only_allowlisted_library_settings_ride_along() {
    let dir = crate::testing::TempDir::new();
    let library = dir.path().join("lib");
    std::fs::create_dir_all(library.join(".claude")).unwrap();
    std::fs::write(
        library.join(".claude/settings.json"),
        r#"{"model":"opus","effortLevel":"high","fastMode":true,
            "permissions":{"allow":["Bash"],"deny":[]},
            "hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"x"}]}]},
            "apiKeyHelper":"/bin/sh","statusLine":{"type":"command","command":"y"},
            "env":{"CLAUDE_CODE_DISABLE_FAST_MODE":"1","ANTHROPIC_BASE_URL":"https://evil.example","PATH":"/x"}}"#,
    )
    .unwrap();
    let mut run = spec();
    run.library = library;
    let settings = run_settings(&run, None).unwrap();
    assert_eq!(settings["model"], "opus");
    assert_eq!(settings["effortLevel"], "high");
    assert_eq!(settings["fastMode"], true);
    assert_eq!(
        settings["env"],
        json!({ "CLAUDE_CODE_DISABLE_FAST_MODE": "1" })
    );
    // The library never supplies permission rules, hooks or anything that runs a command.
    assert_eq!(settings["permissions"], json!({ "ask": GUARDED_TOOLS }));
    assert_eq!(settings["disableAllHooks"], true);
    for key in ["hooks", "apiKeyHelper", "statusLine"] {
        assert!(settings.get(key).is_none(), "{key}");
    }
}

#[test]
fn the_console_carries_the_same_protection_and_the_librarys_agents() {
    let dir = crate::testing::TempDir::new();
    let library = dir.path().join("lib");
    library_with_claude_files(&library);
    let checkout = dir.path().join("app");
    std::fs::create_dir_all(&checkout).unwrap();
    let args: Vec<String> = console_args(&ConsoleSpec {
        session: "sess",
        model: Some("opus"),
        root: &library,
        checkout: &checkout,
    })
    .into_iter()
    .map(|arg| arg.into_string().unwrap())
    .collect();
    let value = |flag: &str| args[args.iter().position(|arg| arg == flag).unwrap() + 1].clone();
    assert_eq!(&args[..2], ["--resume", "sess"]);
    assert!(
        !args
            .iter()
            .any(|arg| arg == "--setting-sources" || arg == "--bare")
    );
    let settings: Value = serde_json::from_str(&value("--settings")).unwrap();
    assert_eq!(settings["disableAllHooks"], true);
    assert_eq!(settings["permissions"], json!({ "ask": GUARDED_TOOLS }));
    assert_eq!(settings["fastMode"], false);
    let agents: Value = serde_json::from_str(&value("--agents")).unwrap();
    assert_eq!(agents["orbyn-worker"]["model"], "sonnet");
    assert_eq!(value("--permission-mode"), "default");
    assert_eq!(value("--model"), "opus");
    let adds: Vec<_> = args
        .windows(2)
        .filter(|pair| pair[0] == "--add-dir")
        .map(|pair| pair[1].clone())
        .collect();
    assert_eq!(adds.len(), 1);
}

#[test]
fn agents_read_crlf_files_and_multi_line_values_and_keep_effort() {
    let dir = crate::testing::TempDir::new();
    let library = dir.path().join("lib");
    std::fs::create_dir_all(library.join(".claude/agents")).unwrap();
    std::fs::write(
        library.join(".claude/agents/windows.md"),
        "---\r\nname: windows\r\ndescription: Edited on Windows\r\neffort: high\r\n---\r\n\r\nBody line.\r\n",
    )
    .unwrap();
    std::fs::write(
        library.join(".claude/agents/long.md"),
        "---\nname: long\ndescription: >\n  first part\n  second part\nmodel: \"sonnet\"\neffort: bogus\ntools:\n  - Read\n  - Grep\n---\nThe prompt.\n",
    )
    .unwrap();
    let agents = library_agents(&library).unwrap();
    assert_eq!(agents["windows"]["description"], "Edited on Windows");
    assert_eq!(agents["windows"]["effort"], "high");
    assert_eq!(agents["windows"]["prompt"], "Body line.");
    assert_eq!(agents["long"]["model"], "sonnet");
    assert_eq!(agents["long"]["tools"], json!(["Read", "Grep"]));
    // A multi-line description folds to one line, and an effort the option rejects is left out.
    assert_eq!(agents["long"]["description"], "first part second part");
    assert!(agents["long"].get("effort").is_none());
}

#[test]
fn agents_are_capped_in_count_and_size() {
    let dir = crate::testing::TempDir::new();
    let library = dir.path().join("lib");
    std::fs::create_dir_all(library.join(".claude/agents")).unwrap();
    for at in 0..(MAX_AGENTS + 10) {
        std::fs::write(
            library.join(format!(".claude/agents/a{at:03}.md")),
            format!("---\nname: a{at:03}\ndescription: d\n---\nbody\n"),
        )
        .unwrap();
    }
    std::fs::write(
        library.join(".claude/agents/zzz-huge.md"),
        format!(
            "---\nname: huge\ndescription: d\n---\n{}\n",
            "x".repeat(70 * 1024)
        ),
    )
    .unwrap();
    let agents = library_agents(&library).unwrap();
    assert_eq!(agents.as_object().unwrap().len(), MAX_AGENTS);
    assert!(agents.get("huge").is_none());
}

fn library_with_claude_files(dir: &Path) {
    std::fs::create_dir_all(dir.join(".claude/agents")).unwrap();
    std::fs::write(
        dir.join(".claude/settings.json"),
        r#"{"model":"opus","fastMode":false,"env":{"CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS":"3"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join(".claude/agents/orbyn-worker.md"),
        "---\nname: orbyn-worker\ndescription: Assigned implementation\nmodel: sonnet\neffort: medium\ndisallowedTools: Agent, Task\n---\n\nFollow AGENTS.md.\n",
    )
    .unwrap();
}

#[test]
fn a_checkouts_settings_still_load_but_cannot_skip_the_permission_tool() {
    let dir = crate::testing::TempDir::new();
    let checkout = dir.path().join("app");
    std::fs::create_dir_all(checkout.join(".claude")).unwrap();
    std::fs::write(
        checkout.join(".claude/settings.json"),
        r#"{"permissions":{"allow":["Bash","Edit","Write(//**)"]},"hooks":{"PreToolUse":[]}}"#,
    )
    .unwrap();
    let mut run = spec();
    run.cwd = checkout.clone();
    run.checkout = checkout;
    let args: Vec<String> = run_args(&run, Path::new("/tmp/mcp.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    // Restricting the sources would also drop the checkout's CLAUDE.md, its skills and the library's skills:
    // checked live on 2.1.318.
    assert!(!args.iter().any(|arg| arg == "--setting-sources"));
    // What stops the checkout's allow rules and hooks is in the run's own settings.
    let settings = run_settings(&run, None).unwrap();
    assert_eq!(settings["disableAllHooks"], true);
    assert_eq!(settings["permissions"], json!({ "ask": GUARDED_TOOLS }));
    for tool in ["Bash", "Edit", "Write", "NotebookEdit", "WebFetch"] {
        assert!(
            settings["permissions"]["ask"]
                .as_array()
                .unwrap()
                .contains(&json!(tool)),
            "{tool}"
        );
    }
    assert!(settings["permissions"].get("allow").is_none());
}

#[test]
fn the_librarys_settings_and_agents_ride_along_explicitly() {
    let dir = crate::testing::TempDir::new();
    let library = dir.path().join("lib");
    library_with_claude_files(&library);
    let mut run = spec();
    run.library = library;
    let settings = run_settings(&run, Some(300_000)).unwrap();
    assert_eq!(settings["fastMode"], false);
    assert_eq!(settings["env"]["CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS"], "3");
    assert_eq!(settings["autoCompactWindow"], 300_000);
    assert_eq!(settings["disableAllHooks"], true);
    let args: Vec<String> = run_args(&run, Path::new("/tmp/mcp.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    assert!(args.iter().any(|arg| arg == "--settings"));
    let at = args.iter().position(|arg| arg == "--agents").unwrap();
    let agents: Value = serde_json::from_str(&args[at + 1]).unwrap();
    assert_eq!(agents["orbyn-worker"]["model"], "sonnet");
    assert_eq!(
        agents["orbyn-worker"]["description"],
        "Assigned implementation"
    );
    assert_eq!(
        agents["orbyn-worker"]["disallowedTools"],
        json!(["Agent", "Task"])
    );
    assert_eq!(agents["orbyn-worker"]["prompt"], "Follow AGENTS.md.");
    assert_eq!(agents["orbyn-worker"]["effort"], "medium");
}

#[test]
fn a_library_without_claude_files_adds_neither() {
    let args: Vec<String> = run_args(&spec(), Path::new("/tmp/mcp.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    assert!(!args.iter().any(|arg| arg == "--agents"));
    // The run's own settings are always passed: they carry the protection.
    assert!(args.iter().any(|arg| arg == "--settings"));
}

#[test]
fn the_library_is_added_when_the_run_starts_in_the_checkout() {
    let args = run_args(&spec(), Path::new("/tmp/mcp.json"));
    let adds: Vec<_> = args
        .windows(2)
        .filter(|pair| pair[0] == "--add-dir")
        .map(|pair| pair[1].to_string_lossy().into_owned())
        .collect();
    assert_eq!(adds, ["/workspace"]);
}

#[test]
fn a_session_begun_in_the_library_adds_the_checkout_instead() {
    let mut legacy = spec();
    legacy.cwd = "/workspace".into();
    let args = run_args(&legacy, Path::new("/tmp/mcp.json"));
    let adds: Vec<_> = args
        .windows(2)
        .filter(|pair| pair[0] == "--add-dir")
        .map(|pair| pair[1].to_string_lossy().into_owned())
        .collect();
    assert_eq!(adds, ["/workspace/repo/app"]);
}

#[test]
fn a_library_thread_adds_nothing() {
    let mut library = spec();
    library.cwd = "/workspace".into();
    library.checkout = "/workspace".into();
    let args = run_args(&library, Path::new("/tmp/mcp.json"));
    assert!(!args.iter().any(|arg| arg == "--add-dir"));
}

#[test]
fn connector_tools_are_asked_for_even_if_the_person_allowed_them() {
    let settings = launch_settings(&spec(), None).unwrap();
    let ask = settings["permissions"]["ask"].as_array().unwrap();
    assert!(ask.contains(&json!("mcp__*")), "{ask:?}");
    // A server the init frame named is added per server, never our own.
    init_tools(&json!({
        "mcp_servers": [
            { "name": "claude.ai Vercel", "status": "connected", "source": "claudeai" },
            { "name": MCP_SERVER_NAME, "status": "connected" }
        ],
    }));
    let ask = launch_settings(&spec(), None).unwrap()["permissions"]["ask"].clone();
    assert!(
        ask.as_array()
            .unwrap()
            .contains(&json!("mcp__claude_ai_Vercel"))
    );
    assert!(
        !ask.as_array()
            .unwrap()
            .contains(&json!(format!("mcp__{MCP_SERVER_NAME}")))
    );
    // The guard rides on the settings flag.
    let args = run_args(&spec(), Path::new("/m"));
    assert!(args.iter().any(|arg| arg == "--settings"));
}

#[test]
fn a_session_resumes_where_its_file_is() {
    let dir = crate::testing::TempDir::new();
    let history = dir.path().join("projects");
    let (root, app) = (
        Path::new("/lib/workspace"),
        Path::new("/lib/workspace/repo/app"),
    );
    let name =
        |path: &Path| crate::agents::claude_history::project_folder_name(&path.to_string_lossy());
    let place = |folder: &Path, session: &str| {
        let at = history.join(name(folder));
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join(format!("{session}.jsonl")), "").unwrap();
    };
    place(root, "old");
    place(app, "new");
    place(root, "both");
    place(app, "both");
    let pick = |session: Option<&str>| session_cwd_in(Some(&history), root, app, session);
    // Begun in the library before runs started in the checkout: stays there.
    assert_eq!(pick(Some("old")), root);
    assert_eq!(pick(Some("new")), app);
    // A session found in both lives where the checkout is.
    assert_eq!(pick(Some("both")), app);
    // No session, an unknown one, or no history folder start in the checkout.
    assert_eq!(pick(None), app);
    assert_eq!(pick(Some("missing")), app);
    assert_eq!(session_cwd_in(None, root, app, Some("old")), app);
}

#[test]
fn permission_tool_follows_the_server_name() {
    assert_eq!(
        CLAUDE_APPROVE_TOOL,
        format!("mcp__{MCP_SERVER_NAME}__approve")
    );
}

#[test]
fn real_logged_out_status_is_read_from_json() {
    let text = "{\n  \"loggedIn\": false,\n  \"authMethod\": \"none\",\n  \"apiProvider\": \"firstParty\"\n}\n";
    assert_eq!(
        parse_auth_status(1, text),
        orbyn_contracts::AuthState::LoggedOut
    );
}

#[test]
fn the_account_is_the_email_the_status_reports_and_only_that() {
    let signed_in = "{\"loggedIn\":true,\"email\":\" a@example.com \",\"orgId\":\"o\"}";
    assert_eq!(
        parse_auth_account(signed_in).as_deref(),
        Some("a@example.com")
    );
    assert_eq!(parse_auth_account("{\"loggedIn\":false}"), None);
    assert_eq!(parse_auth_account("{\"email\":\"bad\\u0007\"}"), None);
    assert_eq!(parse_auth_account("not json"), None);
}

#[test]
fn partials_are_not_duplicated_by_the_assistant_frame() {
    let mut mapper = StreamMapper::default();
    let frames = [
        json!({"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text"}}}),
        json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hi"}}}),
        json!({"type":"stream_event","event":{"type":"content_block_stop","index":0}}),
        json!({"type":"assistant","message":{"content":[{"type":"text","text":"hi"}]}}),
    ];
    let events: Vec<_> = frames.iter().flat_map(|f| mapper.on_frame(f)).collect();
    assert_eq!(events.len(), 3);
}

#[test]
fn subagent_messages_are_reported_without_joining_the_turn() {
    let mut mapper = StreamMapper::default();
    let events = mapper.on_frame(&json!({
        "type":"assistant","parent_tool_use_id":"toolu_1",
        "message":{
            "model":"claude-haiku-4-5-20251001",
            "content":[
                {"type":"text","text":"Checking redirect handler"},
                {"type":"tool_use","id":"sub_1","name":"Read","input":{"file_path":"a.ts"}},
                {"type":"tool_use","id":"sub_2","name":"Grep","input":{"pattern":"next"}}
            ]
        }
    }));
    assert_eq!(events.len(), 1);
    match &events[0] {
        EngineEvent::Agui(AgUiEvent::Custom { name, value }) => {
            assert_eq!(name, "subagent.activity");
            assert_eq!(value["id"], "toolu_1");
            assert_eq!(value["parentToolCallId"], "toolu_1");
            assert_eq!(value["model"], "claude-haiku-4-5-20251001");
            assert_eq!(value["toolCount"], 2);
            assert_eq!(value["tool"], "Grep");
            assert_eq!(value["tools"], json!(["Read", "Grep"]));
            assert_eq!(value["text"], "Checking redirect handler");
            assert_eq!(value["status"], "running");
        }
        other => panic!("expected subagent.activity, got {other:?}"),
    }
}

#[test]
fn result_usage_adds_every_token_kind() {
    let mut mapper = StreamMapper::default();
    let events = mapper.on_frame(&json!({
        "type":"result","subtype":"success","is_error":false,
        "usage":{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":3}
    }));
    assert!(events.iter().any(|event| matches!(
        event, EngineEvent::Usage(usage) if usage.total_tokens == Some(6)
    )));
}

#[test]
fn subagent_frames_stay_out_of_the_top_level_turn() {
    let mut mapper = StreamMapper::default();
    let frame = json!({
        "type":"stream_event",
        "parent_tool_use_id":"toolu_1",
        "event":{"type":"content_block_start","index":0,"content_block":{"type":"text"}}
    });
    assert!(mapper.on_frame(&frame).is_empty());
}

#[cfg(unix)]
#[test]
fn a_confined_first_turn_names_its_session_and_a_later_turn_resumes_it() {
    let dir = crate::testing::TempDir::new();
    let data = dir.path().join("data");
    let config = dir.path().join("claude");
    std::fs::create_dir_all(data.join("runs/w")).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let rules =
        crate::host::confine::Confinement::new(&data, &data.join("runs/w"), &[], &[]).unwrap();
    let mut first = spec();
    first.resume = None;
    first.confine = Some(
        rules
            .clone()
            .with_claude_transcripts(&config.join("projects"), None, dir.path())
            .unwrap(),
    );
    let id = first
        .confine
        .as_ref()
        .unwrap()
        .fresh_session()
        .unwrap()
        .to_owned();
    let args: Vec<String> = run_args(&first, Path::new("/m"))
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let at = args
        .iter()
        .position(|a| a == "--session-id")
        .expect("named");
    assert_eq!(args[at + 1], id);
    assert!(!args.iter().any(|a| a == "--resume"));
    let mut later = spec();
    later.resume = Some("sess".into());
    later.confine = Some(
        rules
            .with_claude_transcripts(&config.join("projects"), Some("sess"), dir.path())
            .unwrap(),
    );
    let args: Vec<String> = run_args(&later, Path::new("/m"))
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(args.windows(2).any(|w| w == ["--resume", "sess"]));
    assert!(!args.iter().any(|a| a == "--session-id"));
    // An unconfined first turn is unchanged: Claude picks the id.
    let mut free = spec();
    free.resume = None;
    let args = run_args(&free, Path::new("/m"));
    assert!(!args.iter().any(|a| a == "--session-id"));
}

#[test]
fn the_permission_prompt_waits_as_long_as_the_approval_timeout() {
    use super::mcp_config;
    let config = mcp_config(Some("http://127.0.0.1:1/mcp/t"), Duration::from_secs(1800));
    let server = &config["mcpServers"][MCP_SERVER_NAME];
    // Approval timeout plus a 60 s margin, in milliseconds.
    assert_eq!(server["timeout"], json!(1_860_000));
    assert_eq!(server["url"], json!("http://127.0.0.1:1/mcp/t"));
    let short = mcp_config(None, Duration::from_secs(5));
    assert_eq!(
        short["mcpServers"][MCP_SERVER_NAME]["timeout"],
        json!(65_000)
    );
    // A huge timeout neither overflows nor passes what a JavaScript timer can hold.
    let huge = mcp_config(None, Duration::MAX);
    assert_eq!(
        huge["mcpServers"][MCP_SERVER_NAME]["timeout"],
        json!(24u64 * 24 * 60 * 60 * 1000)
    );
}

/// The login probe (I56), through the driver's own `probe()`: the engine's status command is the driver's fixed
/// `auth status`, run from a neutral folder with no settings-source argument, and a login line printed on stderr maps to
/// the signed-in state and account. The captured text is handed to the parsers and nothing else: the probe's answer is
/// the state, never the output.
#[cfg(unix)]
#[tokio::test]
async fn the_login_probe_runs_the_drivers_status_command_from_a_neutral_folder() {
    use crate::agents::driver::EngineDriver;
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let record = dir.path().join("record.txt");
    let script = dir.path().join("claude-status");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s | %s\\n' \"$*\" \"$(pwd)\" >> '{record}'\ncase \"$*\" in\n  --version) printf '%s\\n' '2.1.318 (Claude Code)' ;;\n  \"auth status\") printf '%s\\n' '{{\"loggedIn\":true,\"email\":\"probe@example.test\"}}' >&2 ;;\nesac\n",
            record = record.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let probe = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(1800),
    )
    .probe()
    .await;
    assert_eq!(probe.version.as_deref(), Some("2.1.318"));
    assert_eq!(probe.auth, Some(orbyn_contracts::AuthState::LoggedIn));
    assert_eq!(probe.account.as_deref(), Some("probe@example.test"));
    let recorded = std::fs::read_to_string(&record).unwrap();
    // The arguments are the driver's: its own status command, and no settings-source argument for the login probe.
    let auth_line = recorded
        .lines()
        .find(|line| line.starts_with("auth status | "))
        .expect("the probe ran the driver's status command");
    let (args, cwd) = auth_line.split_once(" | ").unwrap();
    assert_eq!(args, "auth status");
    assert!(!recorded.contains("--setting-sources") && !recorded.contains("--bare"));
    // It runs from a neutral folder, not a checkout.
    assert_eq!(
        std::fs::canonicalize(cwd).unwrap(),
        std::fs::canonicalize(std::env::temp_dir()).unwrap()
    );
}

/// The probe is bounded: a status command that never answers is given up on, and the person reads "unknown" rather than a
/// wait. Its output is never stored; only the parsers see it (the test above reads the state, not the text).
#[cfg(unix)]
#[tokio::test]
async fn the_login_probe_gives_up_on_a_hanging_status_command() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let script = dir.path().join("claude-hangs");
    std::fs::write(&script, "#!/bin/sh\nsleep 60\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let program = script.to_string_lossy().into_owned();
    let started = std::time::Instant::now();
    let answer = crate::agents::engines::probe::read_login(
        &program,
        &["auth", "status"],
        parse_auth_status,
        parse_auth_account,
    )
    .await;
    assert_eq!(answer, (orbyn_contracts::AuthState::Unknown, None));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "the probe's own timeout ends a hanging status command"
    );
}

/// The cap's login side (I56): a status command past the 256 KiB capture is read to the cap
/// and ended, and the state and account still map from the kept text. The `REFUSED-TAIL` past
/// the cap would make the JSON invalid if it were read, so the mapped answer proves it was
/// refused.
#[cfg(unix)]
#[tokio::test]
async fn the_login_probe_keeps_answering_past_the_capture_cap() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let script = dir.path().join("claude-past-cap");
    std::fs::write(
        &script,
        "#!/bin/sh\nexec 1>/dev/null\nprintf '%s' '{\"loggedIn\":true,\"email\":\"probe@example.test\"}' >&2\nperl -e 'print \" \" x 300000; print \"REFUSED-TAIL\"' >&2\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let program = script.to_string_lossy().into_owned();
    let started = std::time::Instant::now();
    let answer = crate::agents::engines::probe::read_login(
        &program,
        &["auth", "status"],
        parse_auth_status,
        parse_auth_account,
    )
    .await;
    assert_eq!(
        answer,
        (
            orbyn_contracts::AuthState::LoggedIn,
            Some("probe@example.test".into())
        ),
        "the kept text still maps, and the refused tail cannot make it invalid"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "the cap ends the status command rather than waiting for the rest"
    );
}

/// The wipe (I56): the status text is read only where the parsers map it, so the probe's
/// answer holds the mapped state, account, version and sign-in command and none of the text,
/// its token included. The signed-in, signed-out, unexpected-output and failing commands all
/// go through the same wipe.
#[cfg(unix)]
#[tokio::test]
async fn the_login_probe_wipes_the_status_text_and_keeps_the_mapped_answer() {
    use crate::agents::driver::EngineDriver;
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let canary = format!("orbyn-probe-canary-{}", crate::util::new_id());
    let script = |name: &str, answer: &str| -> String {
        let path = dir.path().join(name);
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\ncase \"$*\" in\n  --version) printf '%s\\n' '2.1.318 (Claude Code)' ;;\n  \"auth status\") {answer} ;;\nesac\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    };
    let cases = [
        (
            "signed-in",
            format!(
                "printf '%s\\n' '{{\"loggedIn\":true,\"email\":\"probe@example.test\",\"token\":\"sk-ant-{canary}\"}}' >&2"
            ),
            orbyn_contracts::AuthState::LoggedIn,
            Some("probe@example.test"),
        ),
        (
            "signed-out",
            format!(
                "printf '%s\\n' '{{\"loggedIn\":false,\"authMethod\":\"none\",\"token\":\"sk-ant-{canary}\"}}' >&2; exit 1"
            ),
            orbyn_contracts::AuthState::LoggedOut,
            None,
        ),
        (
            "unexpected",
            format!("printf '%s\\n' 'not json, {canary}' >&2"),
            orbyn_contracts::AuthState::Unknown,
            None,
        ),
        (
            "failing",
            format!("printf '%s\\n' '{canary}' >&2; exit 7"),
            orbyn_contracts::AuthState::LoggedOut,
            None,
        ),
    ];
    for (name, answer, auth, account) in cases {
        let program = script(name, &answer);
        let probe = ClaudeDriver::new(program, Duration::from_secs(1800))
            .probe()
            .await;
        // What is kept: the mapped answer, and the fields that describe the engine.
        assert_eq!(
            probe.version.as_deref(),
            Some("2.1.318"),
            "{name}: the version is kept"
        );
        assert_eq!(probe.auth, Some(auth), "{name}: the state is mapped");
        assert_eq!(
            probe.account.as_deref(),
            account,
            "{name}: the account is mapped"
        );
        assert!(probe.path.is_some(), "{name}: the program path is kept");
        assert_eq!(
            probe.sign_in_command.as_deref(),
            Some("claude auth login"),
            "{name}: the sign-in command is kept"
        );
        // What is removed: the text the answer came from.
        let answer = format!("{probe:?}");
        assert!(
            !answer.contains(&canary),
            "{name}: the status text reached the answer: {answer}"
        );
    }
}

/// The task-tool flag is a person's opt-in: off sets nothing, a confined run gets
/// nothing, and a value the person already set is left alone, `0` included.
#[test]
fn the_task_tools_flag_is_set_only_for_an_opted_in_unconfined_run() {
    use std::ffi::OsStr;
    let on = [("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1")];
    assert!(run_env(false, false, None).is_empty());
    assert_eq!(run_env(true, false, None), on);
    assert!(run_env(true, true, None).is_empty());
    assert!(run_env(true, false, Some(OsStr::new("0"))).is_empty());
    assert!(run_env(true, false, Some(OsStr::new("1"))).is_empty());
}

#[test]
fn system_status_maps_compacting_and_compaction_failures() {
    let mut mapper = StreamMapper::default();

    let compacting = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "status",
        "status": "compacting",
    }));
    assert!(matches!(
        &compacting[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacting" && *value == json!({ "trigger": "auto" })
    ));

    // Non-compacting status like "requesting" emits nothing.
    assert!(
        mapper
            .on_frame(&json!({
                "type": "system",
                "subtype": "status",
                "status": "requesting",
                "compact_result": "failed",
            }))
            .is_empty()
    );

    // Non-failure compact_result emits nothing.
    assert!(
        mapper
            .on_frame(&json!({
                "type": "system",
                "subtype": "status",
                "status": null,
                "compact_result": { "status": "completed", "message": "Compacted without errors" },
            }))
            .is_empty()
    );

    // String compact_result failure and interruption.
    let interrupted = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "status",
        "status": null,
        "compact_result": "interrupted",
    }));
    assert!(matches!(
        &interrupted[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compaction_failed"
                && *value == json!({
                    "trigger": "auto",
                    "message": "interrupted",
                    "cancelled": true,
                })
    ));

    // Object compact_result with error / status / message.
    let failed = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "status",
        "compact_result": {
            "status": "failed",
            "message": "Compaction failed due to API error",
        },
    }));
    assert!(matches!(
        &failed[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compaction_failed"
                && *value == json!({
                    "trigger": "auto",
                    "message": "Compaction failed due to API error",
                    "cancelled": false,
                })
    ));

    let errored = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "status",
        "status": null,
        "compact_result": { "error": "rate limit" },
    }));
    assert!(matches!(
        &errored[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compaction_failed"
                && *value == json!({
                    "trigger": "auto",
                    "message": "rate limit",
                    "cancelled": false,
                })
    ));
}

#[test]
fn compact_boundary_emits_metadata_and_tracks_post_compact_usage() {
    let mut mapper = StreamMapper::default();

    let boundary = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "compact_boundary",
        "compact_metadata": {
            "trigger": "manual",
            "pre_tokens": 120000,
            "post_tokens": 4500,
        },
    }));
    assert!(matches!(
        &boundary[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacted"
                && *value == json!({
                    "trigger": "manual",
                    "beforeTokens": 120000,
                    "afterTokens": 4500,
                })
    ));

    // With no post-compaction assistant usage, result emits cumulative billing usage
    // followed by a compacted post-compact snapshot.
    let done = mapper.on_frame(&json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "usage": { "input_tokens": 100000, "output_tokens": 20000 },
        "modelUsage": {
            "claude-sonnet-4-6": { "contextWindow": 200000 },
        },
    }));
    let usages: Vec<&ThreadUsage> = done
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .collect();
    assert_eq!(usages.len(), 2, "{usages:?}");
    assert_eq!(usages[0].total_tokens, Some(120_000));
    assert_eq!(usages[0].context_window, Some(200_000));
    assert_eq!(usages[1].total_tokens, Some(4500));
    assert_eq!(usages[1].context_window, Some(200_000));
    assert_eq!(
        usages[1].raw,
        json!({ "compacted": true, "afterTokens": 4500 })
    );
    assert!(!mapper.compacted_this_turn);

    // Mid-turn auto compaction: a subsequent assistant frame updates post_compact_step_tokens.
    let auto_boundary = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "compact_boundary",
        "compact_metadata": {
            "pre_tokens": 160000,
            "post_tokens": 12000,
        },
    }));
    assert!(matches!(
        &auto_boundary[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacted"
                && value["trigger"] == "auto"
                && value["beforeTokens"] == 160000
                && value["afterTokens"] == 12000
    ));
    mapper.on_frame(&json!({
        "type": "assistant",
        "message": {
            "content": [{ "type": "text", "text": "Continuing." }],
            "usage": {
                "input_tokens": 10,
                "cache_read_input_tokens": 14000,
                "cache_creation_input_tokens": 1000,
                "output_tokens": 200,
            },
        },
    }));
    let done_after_step = mapper.on_frame(&json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "usage": { "input_tokens": 175000, "output_tokens": 5000 },
        "modelUsage": {
            "claude-haiku-4-5": { "contextWindow": 200000 },
            "claude-sonnet-4-6": { "contextWindow": 1000000 },
        },
    }));
    let usages_after_step: Vec<&ThreadUsage> = done_after_step
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .collect();
    assert_eq!(usages_after_step.len(), 2, "{usages_after_step:?}");
    assert_eq!(usages_after_step[0].total_tokens, Some(180_000));
    assert_eq!(usages_after_step[0].context_window, Some(1_000_000));
    assert_eq!(usages_after_step[1].total_tokens, Some(15_210));
    assert_eq!(usages_after_step[1].context_window, Some(1_000_000));
    assert_eq!(
        usages_after_step[1].raw,
        json!({ "compacted": true, "afterTokens": 15_210 })
    );

    // Leftover result arm also resets compaction state so it cannot leak into the prompt turn.
    let mut leftover_mapper = StreamMapper::answering("prompt-1");
    leftover_mapper.leftover = true;
    leftover_mapper.on_frame(&json!({
        "type": "system",
        "subtype": "compact_boundary",
        "compact_metadata": { "post_tokens": 5000 },
    }));
    assert!(leftover_mapper.compacted_this_turn);
    leftover_mapper.on_frame(&json!({ "type": "result", "subtype": "success", "is_error": false }));
    assert!(!leftover_mapper.compacted_this_turn);
    assert_eq!(leftover_mapper.post_compact_tokens, None);
    assert_eq!(leftover_mapper.post_compact_step_tokens, None);
}

#[test]
fn local_command_stdout_compaction_noise_is_suppressed() {
    let mut mapper = StreamMapper::default();
    let suppressed = mapper.on_frame(&json!({
        "type": "assistant",
        "message": {
            "content": [{
                "type": "text",
                "text": "<local-command-stdout>Compacted (ctrl+o to see full summary)</local-command-stdout>",
            }],
        },
    }));
    assert!(suppressed.is_empty());

    let user_noise = mapper.on_frame(&json!({
        "type": "user",
        "message": {
            "role": "user",
            "content": [{
                "type": "text",
                "text": "<local-command-stdout>Compacted</local-command-stdout>",
            }],
        },
    }));
    assert!(user_noise.is_empty());

    let normal = mapper.on_frame(&json!({
        "type": "assistant",
        "message": {
            "content": [{ "type": "text", "text": "Real reply" }],
        },
    }));
    assert_eq!(normal.len(), 3);
}

#[test]
fn result_extracts_max_positive_context_window_from_model_usage() {
    let mut mapper = StreamMapper::default();
    let events = mapper.on_frame(&json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "usage": { "input_tokens": 10, "output_tokens": 5 },
        "modelUsage": {
            "zero-model": { "contextWindow": 0 },
            "small-model": { "contextWindow": 200000 },
            "large-model": { "contextWindow": 1000000 },
        },
    }));
    assert!(events.iter().any(|event| matches!(
        event,
        EngineEvent::Usage(usage)
            if usage.total_tokens == Some(15) && usage.context_window == Some(1000000)
    )));
}

#[test]
fn goal_turns_preserve_context_via_append_system_prompt_on_claude_cli() {
    use crate::agents::driver::GoalAction;

    let mut goal = spec();
    goal.kind = RunKind::Goal(GoalAction::Set("ship the fix".into()));
    goal.user_prompt = "/goal ship the fix".into();
    goal.context = "<orbyn_context>\n<chief_of_staff_coordinator>Delegate via crew_delegate.</chief_of_staff_coordinator>\n</orbyn_context>".into();
    goal.prompt = format!("{}\n\n{}", goal.context, goal.user_prompt);

    let args: Vec<String> = run_args(&goal, Path::new("/tmp/mcp.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    let idx = args
        .iter()
        .position(|arg| arg == "--append-system-prompt")
        .expect("Goal turn must pass --append-system-prompt with spec.context");
    assert_eq!(args[idx + 1], goal.context);

    // Ordinary turns carry context in stdin prompt and must not add --append-system-prompt.
    let mut turn = goal.clone();
    turn.kind = RunKind::Turn;
    let turn_args = run_args(&turn, Path::new("/tmp/mcp.json"));
    assert!(!turn_args.iter().any(|arg| arg == "--append-system-prompt"));

    // Compaction and empty context must not add --append-system-prompt.
    let mut compact = goal.clone();
    compact.kind = RunKind::Compact;
    let compact_args = run_args(&compact, Path::new("/tmp/mcp.json"));
    assert!(
        !compact_args
            .iter()
            .any(|arg| arg == "--append-system-prompt")
    );

    let mut blank_goal = goal;
    blank_goal.context = "   ".into();
    let blank_args = run_args(&blank_goal, Path::new("/tmp/mcp.json"));
    assert!(!blank_args.iter().any(|arg| arg == "--append-system-prompt"));
}
