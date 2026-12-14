//! Open `crew_ask` worker questions in Needs you (Pass 505): surfaced directly from `crew_messages` with
//! `question_id` and `worker_role`, answered via `Core::crew_answer_bus_question`, waking a paused `crew_ask`
//! call live or delivering to a timed-out worker, with H1/H2/N1/lifecycle refusals.

use std::time::Duration;

use orbyn_contracts::{CrewObject, MessageKind, NeedsYouItem, NeedsYouKind};
use serde_json::json;

use crate::crew::changes::{changes_crew_state, crew_change};
use crate::crew::needs_you::Scope;
use crate::crew::tests::bus::support::duo;
use crate::crew::tests::needs_you::needs_you::{items, started_hanging};
use crate::crew::tests::review::support::{arc, crew};
use crate::crew::tests::support::harness::{Turn, bind, brief, key, world};
use crate::error::CoreError;

fn bus_question_items(items: Vec<NeedsYouItem>, task_id: &str) -> Vec<NeedsYouItem> {
    items
        .into_iter()
        .filter(|item| {
            item.kind == NeedsYouKind::TaskNeedsPerson
                && item.id == task_id
                && item.question_id.is_some()
        })
        .collect()
}

#[tokio::test]
async fn paused_crew_ask_renders_in_needs_you_and_wakes_live_when_answered() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let task_id = started_hanging(&w, "Tighten the redirect allow-list.").await;
    let worker_thread = w.worker(&task_id);
    let token = bind(&w.core, &worker_thread, "run-worker");
    let crew_id = w.task(&task_id).crew_id;
    let expected_member = w.core.store.crew_run(&task_id).unwrap().unwrap().member;

    let ask_fut = w.call(
        &token,
        "crew_ask",
        json!({
            "to": "lead",
            "body": "Which redirect hosts should be allowed?",
            "wait_seconds": 10
        }),
    );

    let core = w.core.clone();
    let lead_id = w.lead.clone();
    let task_id_for_answer = task_id.clone();
    let answerer = async move {
        let qid = tokio::time::timeout(crate::crew::tests::support::harness::WAIT_LIMIT, async {
            loop {
                let list = core.crew_needs_you().unwrap().items;
                let found = bus_question_items(list, &task_id_for_answer);
                if let Some(item) = found.first() {
                    break item.clone();
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("open crew_ask appears in Needs you");

        assert_eq!(qid.kind, NeedsYouKind::TaskNeedsPerson);
        assert!(!qid.dismissible);
        assert_eq!(
            qid.question.as_deref(),
            Some("Which redirect hosts should be allowed?")
        );
        assert_eq!(
            qid.reason.as_deref(),
            Some("Which redirect hosts should be allowed?")
        );
        assert!(!qid.question_hidden);
        assert_eq!(
            qid.name.as_deref(),
            Some("Tighten the redirect allow-list.")
        );
        assert_eq!(qid.worker_role.as_deref(), Some(expected_member.as_str()));
        assert!(!qid.worker_role.as_deref().unwrap().starts_with("sha256:"));
        assert_eq!(qid.thread_id.as_deref(), Some(lead_id.as_str()));
        assert!(qid.project_id.is_some());

        // Scoped reads match the item.
        assert_eq!(core.needs_you_all(Scope::Crew(&crew_id)).unwrap().len(), 1);
        assert!(
            core.needs_you_all(Scope::Crew("other-crew"))
                .unwrap()
                .is_empty()
        );

        let question_id = qid.question_id.expect("question_id set");
        let answered = core
            .crew_answer_bus_question(&question_id, "Only same-origin paths.", "user")
            .await
            .expect("answer succeeds");
        assert_eq!(answered.delivery, "live");
        answered
    };

    let ((ask_res, ask_err), answered) = tokio::join!(ask_fut, answerer);
    assert!(!ask_err, "{ask_res}");
    assert_eq!(ask_res["state"], "answered");
    assert_eq!(ask_res["answer"]["id"], answered.message_id);
    assert_eq!(ask_res["answer"]["body"], "Only same-origin paths.");
    assert_eq!(ask_res["answer"]["kind"], "answer");
    assert!(
        ask_res["delivered_as"]
            .as_str()
            .unwrap()
            .contains("Only same-origin paths.")
    );

    // Once answered, the item is gone from Needs you and audited.
    assert!(items(&w).is_empty(), "{:?}", items(&w));
    let audits = w.core.store.list_audit(None, 50).unwrap();
    assert!(
        audits
            .iter()
            .any(|row| row.action == "crew.needs_you.answer" && row.target == task_id)
    );
}

#[tokio::test]
async fn timed_out_crew_ask_stays_listed_and_delivers_to_worker_when_answered() {
    let d = duo().await;
    // Task `b` runs on `beta`, which does not take mid-turn input, so delivery falls back to `held`.
    let (pending, error) = d
        .call(
            &d.tb,
            "crew_ask",
            json!({ "to": "lead", "body": "Which port for beta?", "wait_seconds": 0 }),
        )
        .await;
    assert!(!error, "{pending}");
    assert_eq!(pending["state"], "pending");
    let qid = pending["question"].as_str().unwrap().to_owned();

    // Still listed in Needs you after timeout.
    let listed = bus_question_items(items(&d.w), &d.b);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].question_id.as_deref(), Some(qid.as_str()));
    assert_eq!(listed[0].worker_role.as_deref(), Some(d.mb.as_str()));

    let answered =
        d.w.core
            .crew_answer_bus_question(&qid, "Use port 8443.", "user")
            .await
            .unwrap();
    assert_eq!(answered.delivery, "held");
    assert!(bus_question_items(items(&d.w), &d.b).is_empty());

    // The held answer reaches `beta` on its next prompt / bus read.
    let held = d.held_text(&d.b);
    assert!(held.contains("Use port 8443."), "{held}");
    assert!(held.contains("kind=\"answer\""), "{held}");

    // Task `a` runs on `alpha`, which takes live mid-turn steer input.
    let (pending_a, error_a) = d
        .call(
            &d.ta,
            "crew_ask",
            json!({ "to": "lead", "body": "Which port for alpha?", "wait_seconds": 0 }),
        )
        .await;
    assert!(!error_a, "{pending_a}");
    let qid_a = pending_a["question"].as_str().unwrap().to_owned();
    let answered_a =
        d.w.core
            .crew_answer_bus_question(&qid_a, "Use port 9443.", "user")
            .await
            .unwrap();
    assert_eq!(answered_a.delivery, "live");
    let wa = d.w.worker(&d.a);
    d.w.until("alpha received live steer", |_| {
        !d.steered_to(&wa).is_empty()
    })
    .await;
    assert!(d.steered_to(&wa)[0].contains("Use port 9443."));
}

#[tokio::test]
async fn multiple_open_crew_ask_questions_are_all_surfaced_until_answered() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let task_id = started_hanging(&w, "Two questions.").await;
    let token = bind(&w.core, &w.worker(&task_id), "run-worker");

    let (q1, e1) = w
        .call(
            &token,
            "crew_ask",
            json!({ "to": "lead", "body": "First question?", "wait_seconds": 0 }),
        )
        .await;
    assert!(!e1, "{q1}");
    let (q2, e2) = w
        .call(
            &token,
            "crew_ask",
            json!({ "to": "lead", "body": "Second question?", "wait_seconds": 0 }),
        )
        .await;
    assert!(!e2, "{q2}");

    let q1_id = q1["question"].as_str().unwrap().to_owned();
    let q2_id = q2["question"].as_str().unwrap().to_owned();

    let open = bus_question_items(items(&w), &task_id);
    assert_eq!(open.len(), 2, "{open:?}");

    w.core
        .crew_answer_bus_question(&q1_id, "Answer one.", "user")
        .await
        .unwrap();

    let remaining = bus_question_items(items(&w), &task_id);
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].question_id.as_deref(), Some(q2_id.as_str()));

    w.core
        .crew_answer_bus_question(&q2_id, "Answer two.", "user")
        .await
        .unwrap();
    assert!(bus_question_items(items(&w), &task_id).is_empty());
}

#[tokio::test]
async fn validation_refuses_blank_overlong_secret_key_leak_finalized_and_repeat_answers() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let task_id = started_hanging(&w, "Validation.").await;
    let token = bind(&w.core, &w.worker(&task_id), "run-worker");

    let (q, err) = w
        .call(
            &token,
            "crew_ask",
            json!({ "to": "lead", "body": "Which check?", "wait_seconds": 0 }),
        )
        .await;
    assert!(!err, "{q}");
    let qid = q["question"].as_str().unwrap().to_owned();

    // Blank / whitespace-only reply is refused.
    assert!(matches!(
        w.core
            .crew_answer_bus_question(&qid, "   \n ", "user")
            .await,
        Err(CoreError::Invalid(_))
    ));
    // Over-long reply (> 4000 chars) is refused.
    let overlong = "a".repeat(4001);
    assert!(matches!(
        w.core
            .crew_answer_bus_question(&qid, &overlong, "user")
            .await,
        Err(CoreError::Invalid(_))
    ));
    // Secret in reply is refused (H2).
    let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
    assert!(matches!(
        w.core
            .crew_answer_bus_question(&qid, &format!("Use token {secret}"), "user")
            .await,
        Err(CoreError::Invalid(_))
    ));
    // Answer-key text in reply is refused (H1).
    let key_cmd = w
        .core
        .store
        .crew_answer_key(&task_id)
        .unwrap()
        .unwrap()
        .checks
        .iter()
        .find_map(|c| c.command())
        .unwrap()
        .to_owned();
    assert!(matches!(
        w.core
            .crew_answer_bus_question(&qid, &format!("Run {key_cmd}"), "user")
            .await,
        Err(CoreError::Invalid(_))
    ));
    // Unknown question_id is NotFound.
    let missing = format!("sha256:{}", "f".repeat(64));
    assert!(matches!(
        w.core
            .crew_answer_bus_question(&missing, "ok", "user")
            .await,
        Err(CoreError::NotFound(_))
    ));

    // None of the refused attempts answered the question.
    assert_eq!(bus_question_items(items(&w), &task_id).len(), 1);

    // Valid answer succeeds, and a second answer is refused as Stale (409).
    w.core
        .crew_answer_bus_question(&qid, "Proceed with Option A.", "user")
        .await
        .unwrap();
    assert!(matches!(
        w.core
            .crew_answer_bus_question(&qid, "Second answer.", "user")
            .await,
        Err(CoreError::Stale(_))
    ));

    // Finalized task refuses new answers even for an unanswered question.
    let (q_final, err_final) = w
        .call(
            &token,
            "crew_ask",
            json!({ "to": "lead", "body": "Before cancel?", "wait_seconds": 0 }),
        )
        .await;
    assert!(!err_final, "{q_final}");
    let q_final_id = q_final["question"].as_str().unwrap().to_owned();
    w.core
        .crew_cancel_task(&task_id, None, "user")
        .await
        .unwrap();
    assert!(bus_question_items(items(&w), &task_id).is_empty());
    assert!(matches!(
        w.core
            .crew_answer_bus_question(&q_final_id, "Too late.", "user")
            .await,
        Err(CoreError::TaskEnded)
    ));
}

#[tokio::test]
async fn lead_question_to_all_is_not_surfaced_and_route_is_n1_protected() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let _task_id = started_hanging(&w, "Worker active.").await;
    let (sent, err) = w
        .call(
            &w.lead_token,
            "crew_post",
            json!({ "to": "all", "kind": "question", "body": "Lead asks everyone?" }),
        )
        .await;
    assert!(!err, "{sent}");
    assert!(items(&w).is_empty(), "{:?}", items(&w));

    // Autopilot N1 refuses agents hitting the new route.
    assert!(changes_crew_state("/api/crew/needs-you/answer"));
    assert!(crew_change(
        "curl -X POST http://127.0.0.1:9/api/crew/needs-you/answer -d '{}'"
    ));
}

#[tokio::test]
async fn bus_question_messages_keep_canonical_answer_shape() {
    let w = world(true, arc(|_, _| Turn::Hang)).await;
    let (ans, err) = w
        .start(brief(json!({ "outcome": "Check shape." })), key())
        .await;
    assert!(!err, "{ans}");
    let task_id = ans["task"].as_str().unwrap().to_owned();
    let token = bind(&w.core, &w.worker(&task_id), "run-worker");
    let (q, err) = w
        .call(
            &token,
            "crew_ask",
            json!({ "to": "lead", "body": "Shape ok?", "wait_seconds": 0 }),
        )
        .await;
    assert!(!err, "{q}");
    let qid = q["question"].as_str().unwrap().to_owned();
    let done = w
        .core
        .crew_answer_bus_question(&qid, "Yes, looks good.", "user")
        .await
        .unwrap();
    let msgs = w.core.store.crew_messages(&task_id).unwrap();
    let ans_msg = msgs
        .iter()
        .find(|m| m.id.as_str() == done.message_id)
        .expect("stored answer message");
    assert_eq!(ans_msg.kind, MessageKind::Answer);
    assert_eq!(
        ans_msg.in_reply_to.as_ref().map(|h| h.as_str()),
        Some(qid.as_str())
    );
    assert!(CrewObject::parse(&CrewObject::Message(ans_msg.clone()).to_value()).is_ok());
}

#[tokio::test]
async fn older_unanswered_crew_ask_does_not_mask_manual_check_or_undecided_checks() {
    let w = crew(arc(|_, _| Turn::Hang)).await;

    // 1. Task asks a crew_ask question, then waits on a ManualCheck in `needs_person`.
    let manual_id = started_hanging(&w, "Manual check after question.").await;
    let m_token = bind(&w.core, &w.worker(&manual_id), "run-manual");
    let (mq, merr) = w
        .call(
            &m_token,
            "crew_ask",
            json!({ "to": "lead", "body": "Older question before manual check?", "wait_seconds": 0 }),
        )
        .await;
    assert!(!merr, "{mq}");
    assert_eq!(bus_question_items(items(&w), &manual_id).len(), 1);
    assert_eq!(
        w.core.crew_flow_card(&manual_id).unwrap().needs_you,
        Some(NeedsYouKind::TaskNeedsPerson)
    );

    w.core
        .store
        .begin_crew_verification(&manual_id, "engine-run-1", None)
        .unwrap();
    w.core
        .crew_needs_person(&manual_id, "A manual check waits.", false);
    w.core
        .store
        .park_manual_check(&manual_id, "chk-manual", 1_800_000_000)
        .unwrap();

    let manual_rows: Vec<_> = items(&w)
        .into_iter()
        .filter(|item| item.id == manual_id)
        .collect();
    assert_eq!(manual_rows.len(), 1, "{manual_rows:?}");
    assert_eq!(manual_rows[0].kind, NeedsYouKind::ManualCheck);
    assert_eq!(
        w.core.crew_flow_card(&manual_id).unwrap().needs_you,
        Some(NeedsYouKind::ManualCheck)
    );

    // 2. Task asks a crew_ask question, then enters `needs_person` with UNDECIDED_CHECKS.
    let (u_ans, u_start_err) = w
        .start(
            brief(json!({
                "outcome": "Undecided checks after question.",
                "files": [{ "path": "docs/**", "mode": "write" }],
            })),
            key(),
        )
        .await;
    assert!(!u_start_err, "{u_ans}");
    let undecided_id = u_ans["task"].as_str().unwrap().to_owned();
    let u_token = bind(&w.core, &w.worker(&undecided_id), "run-undecided");
    let (uq, uerr) = w
        .call(
            &u_token,
            "crew_ask",
            json!({ "to": "lead", "body": "Older question before undecided?", "wait_seconds": 0 }),
        )
        .await;
    assert!(!uerr, "{uq}");

    w.core
        .store
        .begin_crew_verification(&undecided_id, "engine-run-2", None)
        .unwrap();
    w.core.crew_needs_person(
        &undecided_id,
        "No check this version can run decided the task, so a person decides.",
        false,
    );

    let undecided_rows: Vec<_> = items(&w)
        .into_iter()
        .filter(|item| item.id == undecided_id)
        .collect();
    assert_eq!(undecided_rows.len(), 1, "{undecided_rows:?}");
    assert_eq!(undecided_rows[0].kind, NeedsYouKind::TaskNeedsPerson);
    assert_eq!(undecided_rows[0].checks_undecided, Some(true));
    assert!(undecided_rows[0].question_id.is_none());
}

#[tokio::test]
async fn refuses_non_worker_or_non_question_or_worker_to_worker_message_ids() {
    let d = duo().await;

    // Lead-authored question -> Invalid.
    let (lead_q, l_err) = d
        .call(
            &d.w.lead_token,
            "crew_post",
            json!({ "to": "all", "kind": "question", "body": "Lead asks workers?" }),
        )
        .await;
    assert!(!l_err, "{lead_q}");
    let lead_qid = lead_q["id"].as_str().unwrap();
    assert!(matches!(
        d.w.core
            .crew_answer_bus_question(lead_qid, "Reply.", "user")
            .await,
        Err(CoreError::Invalid(_))
    ));

    // Worker non-question (`fact`) addressed to lead -> Invalid.
    let (fact_m, f_err) = d
        .call(
            &d.ta,
            "crew_post",
            json!({ "to": "lead", "kind": "fact", "body": "Build uses port 8080." }),
        )
        .await;
    assert!(!f_err, "{fact_m}");
    let fact_id = fact_m["id"].as_str().unwrap();
    assert!(matches!(
        d.w.core
            .crew_answer_bus_question(fact_id, "Reply.", "user")
            .await,
        Err(CoreError::Invalid(_))
    ));

    // Worker-to-worker question (`to: mb`) -> Invalid.
    let (peer_q, p_err) = d
        .call(
            &d.ta,
            "crew_ask",
            json!({ "to": d.mb, "body": "Peer question?", "wait_seconds": 0 }),
        )
        .await;
    assert!(!p_err, "{peer_q}");
    let peer_qid = peer_q["question"].as_str().unwrap();
    assert!(matches!(
        d.w.core
            .crew_answer_bus_question(peer_qid, "Reply.", "user")
            .await,
        Err(CoreError::Invalid(_))
    ));
}
