use super::catalog::read_control;
use super::events::{StreamMapper, on_user, rejected_limit};
use super::plan::task_content;
use super::*;
use crate::agents::driver::{EngineOutcome, RunKind};
use orbyn_contracts::AgUiEvent;
use tokio_util::codec::{FramedRead, LinesCodec};

mod catalog_and_plan;
mod controls;
mod instance_env;
mod library_and_usage;
mod probe_and_compact;
mod protocol;

#[test]
fn claude_driver_declares_explicit_capabilities() {
    let caps = ClaudeDriver::new("claude".into(), Duration::from_secs(60))
        .descriptor()
        .capabilities;
    assert!(caps.background_tasks);
    assert!(caps.stop_task);
    assert!(caps.steer);
    assert!(caps.fork);
    assert!(caps.revert);
}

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
        server_url: None,
        run_dir: PathBuf::from("/run"),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
        forge_identity: None,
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

#[cfg(unix)]
#[derive(Clone)]
struct AskedElicitations(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

#[cfg(unix)]
impl crate::agents::driver::claude::ElicitationAsk for AskedElicitations {
    fn question(
        &self,
        questions: Vec<orbyn_contracts::Question>,
    ) -> futures_util::future::BoxFuture<'static, Option<crate::conversation::questions::Answers>>
    {
        let seen = self.0.clone();
        Box::pin(async move {
            let first = &questions[0];
            seen.lock().unwrap().push(format!("question:{}", first.id));
            assert_eq!(first.options[0].label, "prod");
            Some(crate::conversation::questions::Answers::from([(
                first.id.clone(),
                vec!["prod".into()],
            )]))
        })
    }

    fn permission(
        &self,
        detail: Value,
    ) -> futures_util::future::BoxFuture<'static, crate::governance::approvals::Verdict> {
        let seen = self.0.clone();
        Box::pin(async move {
            seen.lock().unwrap().push(format!(
                "permission:{}",
                detail["input"]["url"].as_str().unwrap_or("")
            ));
            crate::governance::approvals::Verdict::Allow
        })
    }
}
