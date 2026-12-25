//! Cross-harness background task lifecycle fixture tests:
//! 1. `backgroundHold` host keeps the session open past `RunFrame::Done` until the task ends.
//! 2. "Background task killed with no result": host crash or run-end without `backgroundHold`
//!    synthesizes `background.task.ended` with `state: "failed"`.
//! 3. `stopTask` routes cleanly to an open background task on a deferred session.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::AgUiEvent;
use serde_json::Value;

use super::*;

fn custom_events(events: &[EngineEvent], wanted: &str) -> Vec<Value> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == wanted => {
                Some(value.clone())
            }
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn background_hold_defers_close_session_until_task_ends() {
    let Some(rig) = standin(
        &[(
            "STANDIN_CAPS",
            "steer,stopTask,background,backgroundReport,backgroundHold",
        )],
        fast(),
    ) else {
        return;
    };
    let post_run: Arc<Mutex<Vec<(String, AgUiEvent)>>> = Arc::new(Mutex::new(Vec::new()));
    let post_run_sink = post_run.clone();
    rig.pool
        .set_background_sink(Arc::new(move |thread_id, event| {
            post_run_sink
                .lock()
                .unwrap()
                .push((thread_id.to_owned(), event));
        }));

    let run_spec = spec("[bg-hold]");
    let expected_thread = run_spec.thread_id.clone();
    let (events, outcome) = start(&rig.driver(), run_spec)
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);

    let started = custom_events(&events, "background.task.started");
    assert_eq!(
        started.len(),
        1,
        "expected background.task.started: {events:?}"
    );
    assert_eq!(started[0]["taskId"], "task-hold-1");
    assert_eq!(started[0]["toolCallId"], "call-hold-1");
    assert_eq!(started[0]["kind"], "shell");
    assert_eq!(started[0]["cwd"], "/repo");
    assert_eq!(started[0]["stoppable"], true);

    // No premature failed event during run end because host declares backgroundHold.
    assert!(
        custom_events(&events, "background.task.ended").is_empty(),
        "held task must not be marked failed on RunFrame::Done"
    );
    // Flush earlier requests through the same host before checking its log.
    let connection = rig.pool.acquire().await.unwrap();
    connection.request("ping", Value::Null).await.unwrap();
    // closeSession must not have been sent yet while the task is still open.
    assert!(
        !rig.log()
            .iter()
            .any(|entry| entry["type"] == "closeSession"),
        "closeSession must be deferred while task-hold-1 is open"
    );

    // Only now may the stand-in deliver the post-run ended frame.
    connection.fire("releaseHeldTask", Value::Null);
    crate::testing::poll_until(Duration::from_secs(3), || {
        post_run
            .lock()
            .unwrap()
            .iter()
            .any(|(tid, ev)| {
                tid == &expected_thread
                    && matches!(ev, AgUiEvent::Custom { name, value } if name == "background.task.ended" && value["taskId"] == "task-hold-1")
            })
            .then_some(())
    })
    .await
    .expect("timed out waiting for post-run background.task.ended");

    let ended = post_run
        .lock()
        .unwrap()
        .iter()
        .find_map(|(_, ev)| match ev {
            AgUiEvent::Custom { name, value } if name == "background.task.ended" => {
                Some(value.clone())
            }
            _ => None,
        })
        .expect("post-run background.task.ended");
    assert_eq!(ended["state"], "finished");
    assert_eq!(ended["exitCode"], 0);

    // Once the last open task ended, the deferred closeSession is sent.
    crate::testing::poll_until(Duration::from_secs(2), || {
        rig.log()
            .iter()
            .any(|entry| entry["type"] == "closeSession")
            .then_some(())
    })
    .await
    .expect("expected deferred closeSession after last task ended");

    rig.pool.shutdown().await;
}

#[tokio::test]
async fn background_task_killed_with_no_result_emits_failed_event() {
    // Case 1: Host crashes mid-run without emitting background `ended`.
    let Some(crash_rig) = standin(&[], fast()) else {
        return;
    };
    let (events, outcome) = start(&crash_rig.driver(), spec("[bg-crash]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert!(
        matches!(
            outcome,
            EngineOutcome::Failed(_) | EngineOutcome::FailedWith(_)
        ),
        "expected crash failure, got {outcome:?}"
    );
    let started = custom_events(&events, "background.task.started");
    assert_eq!(started.len(), 1);
    assert_eq!(started[0]["taskId"], "task-crash-1");

    let ended = custom_events(&events, "background.task.ended");
    assert_eq!(
        ended.len(),
        1,
        "expected synthetic failed ended event: {events:?}"
    );
    assert_eq!(ended[0]["taskId"], "task-crash-1");
    assert_eq!(ended[0]["state"], "failed");
    assert_eq!(ended[0]["reason"], "terminated_without_result");
    crash_rig.pool.shutdown().await;

    // Case 2: Host without `backgroundHold` finishes run while task is still open.
    let Some(no_hold_rig) = standin(
        &[("STANDIN_CAPS", "steer,stopTask,background,backgroundReport")],
        fast(),
    ) else {
        return;
    };
    let (events, outcome) = start(&no_hold_rig.driver(), spec("[bg]"))
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let ended = custom_events(&events, "background.task.ended");
    assert_eq!(
        ended.len(),
        1,
        "expected terminated_on_run_end event: {events:?}"
    );
    assert_eq!(ended[0]["taskId"], "task-1");
    assert_eq!(ended[0]["state"], "failed");
    assert_eq!(ended[0]["reason"], "terminated_on_run_end");
    no_hold_rig.pool.shutdown().await;
}

#[tokio::test]
async fn stop_task_routes_cleanly_to_open_background_task() {
    let Some(rig) = standin(
        &[(
            "STANDIN_CAPS",
            "steer,stopTask,background,backgroundReport,backgroundHold",
        )],
        fast(),
    ) else {
        return;
    };
    let post_run: Arc<Mutex<Vec<(String, AgUiEvent)>>> = Arc::new(Mutex::new(Vec::new()));
    let post_run_sink = post_run.clone();
    rig.pool
        .set_background_sink(Arc::new(move |thread_id, event| {
            post_run_sink
                .lock()
                .unwrap()
                .push((thread_id.to_owned(), event));
        }));

    let run_spec = spec("[bg-hold-stop]");
    let thread_id = run_spec.thread_id.clone();
    let (_, outcome) = start(&rig.driver(), run_spec)
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);

    // Wrong thread must not stop another thread's task.
    assert!(
        !rig.pool
            .stop_background_task("other-thread", "task-hold-stop")
            .await
            .unwrap()
    );
    // Right thread routes stopTask cleanly.
    assert!(
        rig.pool
            .stop_background_task(&thread_id, "task-hold-stop")
            .await
            .unwrap()
    );

    assert!(
        rig.log()
            .iter()
            .any(|entry| entry["type"] == "stopTask" && entry["taskId"] == "task-hold-stop"),
        "expected stopTask request in host log"
    );

    crate::testing::poll_until(Duration::from_secs(2), || {
        post_run
            .lock()
            .unwrap()
            .iter()
            .any(|(tid, ev)| {
                tid == &thread_id
                    && matches!(ev, AgUiEvent::Custom { name, value } if name == "background.task.ended" && value["state"] == "stopped")
            })
            .then_some(())
    })
    .await
    .expect("timed out waiting for stopped background.task.ended");

    rig.pool.shutdown().await;
}

#[tokio::test]
async fn stop_background_task_propagates_host_rpc_errors() {
    let Some(rig) = standin(
        &[
            (
                "STANDIN_CAPS",
                "steer,stopTask,background,backgroundReport,backgroundHold",
            ),
            ("STANDIN_STOP_TASK_FAIL", "1"),
        ],
        fast(),
    ) else {
        return;
    };

    let run_spec = spec("[bg-hold-stop]");
    let thread_id = run_spec.thread_id.clone();
    let (_, outcome) = start(&rig.driver(), run_spec)
        .await
        .unwrap()
        .outcome()
        .await;
    assert_eq!(outcome, EngineOutcome::Completed);

    let err = rig
        .pool
        .stop_background_task(&thread_id, "task-hold-stop")
        .await
        .expect_err("stopTask RPC failure must propagate instead of returning false");
    assert!(
        matches!(
            err,
            crate::agents::driver::host::connection::RequestError::Failed(_)
        ),
        "expected RequestError::Failed, got {err:?}"
    );

    rig.pool.shutdown().await;
}
