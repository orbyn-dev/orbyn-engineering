//! Integrated end-to-end Quiet Chief (`ToolOnly`) journey verification (`#4668` / `#4677`).

use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, CHIEF_COMMS_MODE_EVENT, CHIEF_EMPTY_NOTICE_EVENT, CHIEF_INTERNAL_TEXT_EVENT,
    CHIEF_MESSAGE_EVENT, CHIEF_SILENT_HANDOFF_EVENT, ChiefCommsMode, ForkThread, RunState,
};
use serde_json::json;
use tokio::sync::oneshot;

use super::e2e_harness::{
    Harness, agui, assert_zero_leak, finish, mcp_tell, mk_thread, scratch, wait_live,
};
use crate::agents::driver::EngineOutcome;

#[tokio::test]
async fn journey_parallel_workers_silent_wake_final_voice_and_zero_leak_consumers() {
    let h = Harness::open().await;
    let s = &h.core.store;

    // Turn 1: private reasoning/scratchpad + tool call + mid-run `update` -> Live Voice immediately.
    let (c1, l1) = (Arc::clone(&h.core), h.live.clone());
    h.drv.push(move |spec, tx, _| async move {
        assert!(spec.prompt.contains("User communication (`tool_only` mode"));
        let role = "assistant".into();
        agui(
            &tx,
            AgUiEvent::ReasoningMessageStart {
                message_id: "r1".into(),
                role,
            },
        );
        agui(
            &tx,
            AgUiEvent::ReasoningMessageContent {
                message_id: "r1".into(),
                delta: "PRIVATE_RUST_CANARY_1".into(),
            },
        );
        agui(
            &tx,
            AgUiEvent::ReasoningMessageEnd {
                message_id: "r1".into(),
            },
        );
        scratch(&tx, "raw-1", "PRIVATE_RUST_CANARY_1 draft", true);
        let tc = "tc1".to_owned();
        agui(
            &tx,
            AgUiEvent::ToolCallStart {
                tool_call_id: tc.clone(),
                tool_call_name: "crew_delegate".into(),
            },
        );
        agui(&tx, AgUiEvent::ToolCallEnd { tool_call_id: tc });
        let out = mcp_tell(
            &c1,
            &spec,
            "update",
            "Dispatched Builder and Reviewer.",
            &["builder", "reviewer"],
        )
        .await;
        assert_eq!(out["delivered"], true);
        wait_live(&l1, "Dispatched Builder and Reviewer.").await;
        finish(&tx, EngineOutcome::Completed);
    });
    let r1 = h.admit_wait("Build and review X").await;
    assert_eq!(r1.state, RunState::Completed);
    assert_eq!(r1.chief_comms_mode, Some(ChiefCommsMode::ToolOnly));
    assert!(!r1.chief_silent_handoff);
    assert!(h.has_custom(&h.lead.id, CHIEF_INTERNAL_TEXT_EVENT, |v| {
        v["text"]
            .as_str()
            .unwrap()
            .contains("PRIVATE_RUST_CANARY_1")
    }));
    let m1 = h.custom(&h.lead.id, CHIEF_MESSAGE_EVENT);
    assert_eq!(
        (m1.len(), &m1[0]["kind"], &m1[0]["workerRefs"]),
        (1, &json!("update"), &json!(["builder", "reviewer"]))
    );

    // Turn 2: silent fast-worker `<crew-bot-results>` wake while Reviewer is still in flight.
    let worker = mk_thread(
        s,
        &h.lead.project_id,
        &h.lead.cwd,
        Some(&h.lead.id),
        Some("subagent"),
    );
    super::tests::attach_formal_crew_worker(&h.core, &h.lead, &worker);
    let task_id = s.crew_tasks_led_by(&h.lead.id).unwrap()[0].id.clone();

    h.drv.push(|spec, tx, _| async move {
        assert!(spec.user_prompt.contains("<crew-bot-results>"));
        scratch(&tx, "raw-2", "PRIVATE_RUST_CANARY_2 waiting", true);
        finish(&tx, EngineOutcome::Completed);
    });
    let r2 = h.wake_wait("builder", "Built.", 2).await;
    assert!(r2.state == RunState::Completed && r2.chief_silent_handoff);
    assert_eq!(h.custom(&h.lead.id, CHIEF_SILENT_HANDOFF_EVENT).len(), 1);
    assert_eq!(
        s.thread(&h.lead.id).unwrap().last_run_silent_handoff,
        Some(true)
    );
    assert_eq!(s.run_assistant_reply(&h.lead.id, &r2.id).unwrap(), None);
    assert_eq!(
        h.live.sent_texts(),
        vec!["Dispatched Builder and Reviewer."]
    );

    // Turn 3: Reviewer finishes -> `final` with `worker_refs`, zero leaks, Live Voice speaks once.
    s.move_crew_task(&task_id, "cancelled", None).unwrap();
    let c3 = Arc::clone(&h.core);
    h.drv.push(move |spec, tx, _| async move {
        scratch(&tx, "raw-3", "PRIVATE_RUST_CANARY_3 synthesis", true);
        let out = mcp_tell(
            &c3,
            &spec,
            "final",
            "All parallel checks passed.",
            &["builder", "reviewer"],
        )
        .await;
        assert_eq!(out["delivered"], true);
        finish(&tx, EngineOutcome::Completed);
    });
    let r3 = h.wake_wait("reviewer", "Ok.", 3).await;
    assert!(r3.state == RunState::Completed && !r3.chief_silent_handoff);
    wait_live(&h.live, "All parallel checks passed.").await;

    let all = h.custom(&h.lead.id, CHIEF_MESSAGE_EVENT);
    assert_eq!(
        (all.len(), &all[1]["kind"], &all[1]["workerRefs"]),
        (2, &json!("final"), &json!(["builder", "reviewer"]))
    );
    assert_eq!(s.thread(&h.lead.id).unwrap().last_run_silent_handoff, None);
    let reply3 = s.run_assistant_reply(&h.lead.id, &r3.id).unwrap();
    assert_eq!(reply3.as_deref(), Some("All parallel checks passed."));
    let canaries = [
        "PRIVATE_RUST_CANARY_1",
        "PRIVATE_RUST_CANARY_2",
        "PRIVATE_RUST_CANARY_3",
        "<crew-chief-nudge",
    ];
    assert_zero_leak(
        s,
        &h.lead.id,
        &[&r1.id, &r2.id, &r3.id],
        "All parallel checks passed.",
        &canaries,
    );
    let cap = crate::crew::history_boundary::capture(s, &h.lead, &[r1.id, r2.id, r3.id]).unwrap();
    assert!(
        cap.block.contains("All parallel checks passed.")
            && !cap.block.contains("PRIVATE_RUST_CANARY_")
    );
    assert_eq!(
        h.live.sent_texts(),
        vec![
            "Dispatched Builder and Reviewer.",
            "All parallel checks passed."
        ]
    );
    h.shutdown().await;
}

#[tokio::test]
async fn journey_question_fork_quietness_and_error_stop_safety() {
    let h = Harness::open().await;
    let s = &h.core.store;

    // 1. `question` flow -> Live Voice announces immediately -> user answers -> `final`.
    let (cq, lq) = (Arc::clone(&h.core), h.live.clone());
    h.drv.push(move |spec, tx, _| async move {
        scratch(&tx, "raw-q", "PRIVATE_Q_CANARY staging", true);
        let reply = mcp_tell(&cq, &spec, "question", "Deploy to staging?", &[]).await;
        assert!(
            reply["hint"]
                .as_str()
                .unwrap()
                .contains("End your turn now")
        );
        wait_live(&lq, "Deploy to staging?").await;
        finish(&tx, EngineOutcome::Completed);
    });
    assert_eq!(
        h.admit_wait("Prepare release").await.state,
        RunState::Completed
    );

    let ca = Arc::clone(&h.core);
    h.drv.push(move |spec, tx, _| async move {
        let _ = mcp_tell(&ca, &spec, "final", "Deployed to staging.", &[]).await;
        finish(&tx, EngineOutcome::Completed);
    });
    assert_eq!(
        h.admit_wait("Yes, deploy.").await.state,
        RunState::Completed
    );
    wait_live(&h.live, "Deployed to staging.").await;
    assert_eq!(
        h.live.sent_texts(),
        vec!["Deploy to staging?", "Deployed to staging."]
    );

    // 2. Real Core::fork_thread preserves `run_id = NULL` historical quietness & zero leaks.
    let req = ForkThread {
        run_id: None,
        title: Some("Forked".into()),
        side: false,
        before: false,
    };
    let forked = h.core.fork_thread(&h.lead.id, &req, "user").await.unwrap();
    let f_evs = s.events_after(&forked.id, 0, 500).unwrap();
    assert!(!f_evs.is_empty() && f_evs.iter().all(|r| r.run_id.is_none()));
    assert!(
        h.has_custom(&forked.id, CHIEF_COMMS_MODE_EVENT, |v| v["mode"]
            == "tool_only")
    );
    assert!(h.has_custom(&forked.id, CHIEF_INTERNAL_TEXT_EVENT, |v| {
        v["text"].as_str().unwrap().contains("PRIVATE_Q_CANARY")
    }));
    assert_eq!(h.custom(&forked.id, CHIEF_MESSAGE_EVENT).len(), 2);
    assert_zero_leak(
        s,
        &forked.id,
        &[],
        "Deployed to staging.",
        &["PRIVATE_Q_CANARY"],
    );

    // 3. Safety preservation: RunError/Failed & user Stop (Cancelled) never trigger fallback/nudge.
    h.drv.push(|_, tx, _| async move {
        scratch(&tx, "raw-err", "PRIVATE_ERR_CANARY draft", true);
        let err = AgUiEvent::RunError {
            message: "upstream 503".into(),
            code: Some("provider".into()),
        };
        agui(&tx, err);
        finish(&tx, EngineOutcome::Failed("upstream 503".into()));
    });
    let r_err = h.admit_wait("trigger error").await;
    assert_eq!(r_err.state, RunState::Failed);
    assert!(h.has_ev(
        &r_err.id,
        |e| matches!(e, AgUiEvent::RunError { message, .. } if message.contains("503"))
    ));

    let (started_tx, started_rx) = oneshot::channel::<()>();
    h.drv.push(move |_, tx, cancel| async move {
        scratch(&tx, "raw-stop", "PRIVATE_STOP_CANARY draft", false);
        let _ = started_tx.send(());
        cancel.cancelled().await;
        finish(&tx, EngineOutcome::Cancelled);
    });
    let stop_id = h
        .core
        .runs
        .admit(&h.lead.id, "long turn", "user")
        .unwrap()
        .id;
    started_rx.await.expect("started");
    h.core.runs.cancel(&stop_id).unwrap();
    let r_stop = h.wait_run(&stop_id).await;
    assert_eq!(r_stop.state, RunState::Cancelled);
    assert!(h.has_ev(
        &r_stop.id,
        |e| matches!(e, AgUiEvent::RunFinished { outcome: Some(o), .. } if o["type"] == "cancelled")
    ));
    assert!(h.has_custom(
        &h.lead.id,
        CHIEF_INTERNAL_TEXT_EVENT,
        |v| v["internalMessageId"] == "raw-stop" && v["done"] == true
    ));
    assert_eq!(h.audit_n("crew.chief_comms.fallback"), 0);
    assert_eq!(h.audit_n("crew.chief_comms.empty_nudge"), 0);
    assert!(h.custom(&h.lead.id, CHIEF_EMPTY_NOTICE_EVENT).is_empty());
    assert_zero_leak(
        s,
        &h.lead.id,
        &[&r_err.id, &r_stop.id],
        "Deployed to staging.",
        &["PRIVATE_ERR_CANARY", "PRIVATE_STOP_CANARY"],
    );
    assert!(
        h.live
            .sent_texts()
            .iter()
            .all(|t| !t.contains("PRIVATE_ERR_CANARY") && !t.contains("PRIVATE_STOP_CANARY"))
    );
    h.shutdown().await;
}
