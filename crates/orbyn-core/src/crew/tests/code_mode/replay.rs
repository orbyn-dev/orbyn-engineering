//! Code Mode, recorded runs: what a run stores, and how a lost run replays from its record,
//! across a real restart.

use crate::crew::tests::code_mode::code_mode::{
    effect_binding, lost_run, next_pending_for, recorded_call, run_text, stored_call, tool_calls,
};
use crate::crew::tests::review::support::lead_binding;
use crate::crew::tests::support::harness::{Turn, World, world};
use crate::tools::mcp::McpBinding;
use crate::tools::mcp::code::fake::Fake;
use orbyn_contracts::CodeRunStatus;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn a_run_is_recorded_with_its_script_calls_and_result() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    w.core
        .code_runs
        .set_executor(Arc::new(Fake), Duration::from_secs(10));
    let lead = lead_binding(&w);
    let done = run_text(&w, &lead, json!({ "code": "call orbyn_environment_read" })).await;
    let id = done["runId"].as_str().unwrap();
    let record = w.core.code_run_record(id).unwrap();
    assert_eq!(record.status, orbyn_contracts::CodeRunStatus::Completed);
    assert_eq!(
        record.script.as_deref(),
        Some("call orbyn_environment_read")
    );
    assert_eq!(record.calls.len(), 1);
    let call = recorded_call(&record, 1);
    assert_eq!(call.tool, "orbyn_environment_read");
    assert_eq!(call.status, "ok");
    assert!(call.preview.as_deref().unwrap().contains(&w.lead));
    assert!(record.result.is_some() && record.ended_at.is_some() && record.pending.is_empty());
    let listed = w.core.code_runs_list(&w.lead).unwrap();
    assert_eq!(listed.runs.len(), 1);
    let row = listed
        .runs
        .iter()
        .find(|row| row.run_id == id)
        .expect("the run's row in the list");
    assert_eq!(row.calls, 1);
    assert!(w.core.code_runs_list("nobody").unwrap().runs.is_empty());
}

#[tokio::test]
async fn a_run_id_that_is_not_ours_is_not_found_and_the_flag_gates_every_read() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    for id in ["", "../x", "a b", &"x".repeat(65), "no-such-run"] {
        assert!(w.core.code_run_record(id).is_err(), "{id:?}");
    }
    assert!(w.core.code_mode_setting("bad id!").is_err());
}

#[tokio::test]
async fn a_lost_run_replays_its_recorded_calls_without_running_them_again() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let lead = lead_binding(&w);
    let (id, code) = lost_run(&w, &lead).await;
    let record = w.core.code_run_record(&id).unwrap();
    assert_eq!(record.status, orbyn_contracts::CodeRunStatus::Error);
    assert_eq!(record.error.as_ref().unwrap().kind, "lost");
    // The lost reply, and a resume without the code cannot revive it.
    let lost = run_text(&w, &lead, json!({ "run_id": id })).await;
    assert_eq!(lost["error"]["kind"], "lost", "{lost}");
    let before = tool_calls(&w);
    w.core
        .code_runs
        .set_executor(Arc::new(Fake), Duration::from_secs(10));
    let done = run_text(&w, &lead, json!({ "code": code, "run_id": id })).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert_eq!(done["runId"], json!(id));
    assert_eq!(done["result"].as_array().unwrap().len(), 2, "{done}");
    assert_eq!(
        tool_calls(&w) - before,
        2,
        "the outer call and the one new inner call; the recorded call answered again without running"
    );
    let record = w.core.code_run_record(&id).unwrap();
    assert_eq!(record.status, orbyn_contracts::CodeRunStatus::Completed);
    assert_eq!(record.resumes, 1);
    assert_eq!(record.calls.len(), 2);
    // Finished and out of memory, a resume answers from the record.
    w.core.code_runs.forget_all();
    let again = run_text(&w, &lead, json!({ "run_id": id })).await;
    assert_eq!(again["status"], "completed", "{again}");
}

/// The rows the tool wrote at its effect boundary: attachment rows on the lead thread. The audit
/// rows a call writes are a separate record and never stand in for the effect.
fn attachments(w: &World) -> Vec<orbyn_contracts::Attachment> {
    w.core
        .store
        .list_attachments(&w.lead)
        .expect("the lead thread's attachments read")
        .into_iter()
        .map(|(attachment, _)| attachment)
        .collect()
}

#[tokio::test]
async fn a_run_replayed_after_a_real_restart_does_not_repeat_its_effect() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    w.core
        .code_runs
        .set_executor(Arc::new(Fake), Duration::from_millis(80));
    let lead = effect_binding(&w);
    // The first call is an effect tool, so its row is the effect boundary. The five seconds after it
    // keep the first run live through a real restart; the same line runs on the replay, which then
    // answers the recorded call from the record and finishes.
    let code = format!(
        "call orbyn_attachment_add {{\"thread_id\":\"{}\",\"path\":\"src/base.txt\"}}\nsleep 5000",
        w.lead
    );
    let paused = run_text(&w, &lead, json!({ "code": &code })).await;
    assert_eq!(paused["status"], "paused", "{paused}");
    let run_id = paused["runId"]
        .as_str()
        .expect("a paused run names its id")
        .to_owned();
    assert_eq!(attachments(&w).len(), 0, "nothing ran before the approval");
    let approval = next_pending_for(&w, &w.lead, &run_id).await;
    w.core
        .gate
        .decide_with(&approval.id, true, false, None, "test-person")
        .expect("the person allows the script's call");
    w.until("the approved effect is recorded", |w| {
        stored_call(w, &run_id, 1).status == "ok"
    })
    .await;

    let written = attachments(&w);
    assert_eq!(
        written.len(),
        1,
        "the tool wrote exactly one attachment row"
    );
    let attachment_id = written
        .into_iter()
        .next()
        .expect("the one attachment row")
        .id;
    let record = w
        .core
        .code_run_record(&run_id)
        .expect("the paused run's record reads");
    assert_eq!(record.status, CodeRunStatus::Paused, "{record:?}");
    assert_eq!(record.calls.len(), 1, "{record:?}");
    let before = stored_call(&w, &run_id, 1);
    assert_eq!(before.tool, "orbyn_attachment_add");
    assert_eq!(before.status, "ok");
    assert!(before.effect, "the recorded call is an effect call");
    let preview = before.preview;
    let result = before.result.expect("a small result is kept whole");
    let calls = tool_calls(&w);

    // A real restart: the process's core goes away and a new one opens the same data folder.
    let w = w.restart().await;
    let recovered = w
        .core
        .code_run_record(&run_id)
        .expect("the lost run's record reads");
    assert_eq!(recovered.status, CodeRunStatus::Error, "{recovered:?}");
    assert_eq!(
        recovered.error.as_ref().map(|error| error.kind.as_str()),
        Some("lost"),
        "{recovered:?}"
    );
    assert_eq!(recovered.calls.len(), 1, "the record kept the call");
    let call = recorded_call(&recovered, 1);
    assert_eq!(call.tool, "orbyn_attachment_add");
    assert_eq!(call.status, "ok");
    assert_eq!(call.preview, preview, "the same preview");
    assert_eq!(attachments(&w).len(), 1, "the effect is still the one row");

    // The replay gets the same code: the recorded call answers from the record, nothing runs it
    // again, and the effect boundary stays at one.
    w.core
        .code_runs
        .set_executor(Arc::new(Fake), Duration::from_secs(10));
    let lead = lead_binding(&w);
    let replayed = run_text(&w, &lead, json!({ "code": &code, "run_id": &run_id })).await;
    assert_eq!(replayed["status"], "completed", "{replayed}");
    assert_eq!(replayed["runId"], json!(run_id));
    let recorded: Value = serde_json::from_str(&result).expect("the stored result is JSON");
    assert_eq!(replayed["result"], json!([recorded]), "{replayed}");
    let written = attachments(&w);
    assert_eq!(written.len(), 1, "the replay repeated no effect");
    assert!(
        written.iter().any(|row| row.id == attachment_id),
        "the row is the first run's"
    );
    assert_eq!(
        tool_calls(&w),
        calls + 1,
        "only the outer orbyn_code_run call ran; the recorded inner call did not"
    );
    let record = w
        .core
        .code_run_record(&run_id)
        .expect("the replayed run's record reads");
    assert_eq!(record.status, CodeRunStatus::Completed, "{record:?}");
    assert_eq!(record.resumes, 1, "{record:?}");
    assert_eq!(record.calls.len(), 1, "the replay added no call row");
    assert_eq!(
        recorded_call(&record, 1).preview,
        preview,
        "the same result answer"
    );
    let after = stored_call(&w, &run_id, 1);
    assert_eq!(after.result, Some(result), "the stored result is unchanged");
}

/// Only built with the `code-mode` feature (a workspace test run turns it on through `orbynd`).
/// The same restart, with the real QuickJS executor instead of the scripted one: a replay of real
/// JavaScript must reach the same calls in the same order, so the recorded first call answers from the
/// record, the in-flight second call ends the run as lost, and the first effect is never written twice.
#[cfg(feature = "code-mode")]
#[tokio::test]
async fn real_javascript_replay_reaches_the_in_flight_call_without_repeating_the_first() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    w.core.code_runs.set_executor(
        Arc::new(orbyn_code_sandbox::QuickJsExecutor),
        Duration::from_millis(300),
    );
    let lead = effect_binding(&w);
    let code = format!(
        "const first = await tools.orbyn_attachment_add({{ thread_id: \"{thread}\", path: \"src/base.txt\" }});\n\
         await tools.orbyn_thread_organize({{ thread_id: \"{thread}\", pinned: true }});\n\
         return first;",
        thread = w.lead
    );
    let paused = run_text(&w, &lead, json!({ "code": &code })).await;
    assert_eq!(paused["status"], "paused", "{paused}");
    let run_id = paused["runId"]
        .as_str()
        .expect("a paused run names its id")
        .to_owned();
    let first = next_pending_for(&w, &w.lead, &run_id).await;
    w.core
        .gate
        .decide_with(&first.id, true, false, None, "test-person")
        .expect("the person allows the first call");
    // The second call now waits for the person: the run is live, with one finished call. Bounded on
    // the harness clock so a second call that never pends fails by name instead of spinning the
    // test binary.
    let second = tokio::time::timeout(crate::crew::tests::support::harness::WAIT_LIMIT, async {
        loop {
            let next = next_pending_for(&w, &w.lead, &run_id).await;
            if next.id != first.id {
                break next;
            }
        }
    })
    .await
    .expect("the second call became pending for the person");
    assert_eq!(second.via.as_ref().map(|via| via.call), Some(2));
    assert_eq!(attachments(&w).len(), 1, "the first effect ran once");
    let recorded = stored_call(&w, &run_id, 1);
    assert_eq!(recorded.tool, "orbyn_attachment_add");
    assert_eq!(recorded.status, "ok");

    let w = w.restart().await;
    w.core.code_runs.set_executor(
        Arc::new(orbyn_code_sandbox::QuickJsExecutor),
        Duration::from_millis(300),
    );
    let lead = lead_binding(&w);
    let replayed = run_text(&w, &lead, json!({ "code": &code, "run_id": &run_id })).await;
    // The first call answered from the record, so the replay reached the second call in the same order
    // with the same arguments; that call was in flight with an effect, so the run ends as lost for that
    // reason (a changed order or argument would end it as "not repeatable" instead).
    assert_eq!(replayed["status"], "error", "{replayed}");
    assert_eq!(replayed["error"]["kind"], "lost", "{replayed}");
    assert!(
        replayed["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("may have changed something")),
        "{replayed}"
    );
    assert_eq!(attachments(&w).len(), 1, "the replay repeated no effect");
    let after = stored_call(&w, &run_id, 1);
    assert_eq!(
        after.result, recorded.result,
        "the first answer is the recorded one"
    );
}

#[tokio::test]
async fn a_replay_with_other_code_or_another_call_ends_as_lost() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let lead = lead_binding(&w);
    let (id, code) = lost_run(&w, &lead).await;
    w.core
        .code_runs
        .set_executor(Arc::new(Fake), Duration::from_secs(10));
    let changed = run_text(
        &w,
        &lead,
        json!({ "code": format!("{code}\ncall orbyn_environment_read"), "run_id": id }),
    )
    .await;
    assert_eq!(changed["error"]["kind"], "lost", "{changed}");
    assert!(
        changed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not repeatable")
    );
    // The same code, but the record says the first call was another tool.
    w.core
        .store
        .code_call_tamper(&id, 1, Some("orbyn_thread_list"), None, None)
        .unwrap();
    let before = tool_calls(&w);
    let mismatch = run_text(&w, &lead, json!({ "code": code, "run_id": id })).await;
    assert_eq!(mismatch["error"]["kind"], "lost", "{mismatch}");
    assert_eq!(
        tool_calls(&w),
        before + 1,
        "only the outer call is recorded; nothing ran after the mismatch"
    );
}

#[tokio::test]
async fn a_call_with_an_effect_in_flight_at_the_restart_ends_the_replay_as_lost() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let lead = lead_binding(&w);
    let (id, code) = lost_run(&w, &lead).await;
    w.core
        .store
        .code_call_tamper(&id, 1, None, Some("running"), Some(true))
        .unwrap();
    w.core
        .code_runs
        .set_executor(Arc::new(Fake), Duration::from_secs(10));
    let before = tool_calls(&w);
    let lost = run_text(&w, &lead, json!({ "code": &code, "run_id": id })).await;
    assert_eq!(lost["error"]["kind"], "lost", "{lost}");
    assert!(
        lost["error"]["message"]
            .as_str()
            .unwrap()
            .contains("may have changed something")
    );
    assert_eq!(tool_calls(&w), before + 1, "only the outer call");
    // A read that was in flight is simply run again.
    w.core
        .store
        .code_call_tamper(&id, 1, None, Some("running"), Some(false))
        .unwrap();
    let done = run_text(&w, &lead, json!({ "code": &code, "run_id": id })).await;
    assert_eq!(done["status"], "completed", "{done}");
}

#[tokio::test]
async fn only_the_runs_own_thread_can_replay_it() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let lead = lead_binding(&w);
    let (id, code) = lost_run(&w, &lead).await;
    let other = McpBinding {
        scope: crate::governance::approvals::RunScope {
            thread_id: "someone-else".into(),
            ..lead.scope.clone()
        },
        ..lead.clone()
    };
    let refused = run_text(&w, &other, json!({ "code": code, "run_id": id })).await;
    assert_eq!(refused["error"]["kind"], "lost", "{refused}");
    assert_eq!(
        w.core.code_run_record(&id).unwrap().status,
        orbyn_contracts::CodeRunStatus::Error,
        "still lost"
    );
}
