//! Tests for #4439 (B01 · Refresh Needs You decisions and reject stale responses):
//! deterministic item versions, optimistic-concurrency stale rejection (409),
//! non-mutation guarantees of dismissal, expired hold fail-closed + single-outcome races,
//! and `ShellEvent::DataChanged("crew:needs-you")` emission on mutations.

use orbyn_contracts::{
    AutopilotHeldState, CrewId, CrewMember, CrewObject, CrewRole, CrewTimestamp, CrewToken,
    NeedsYouKind, ShellEvent,
};
use serde_json::json;

use super::core::{item_of, items, started_hanging};
use crate::crew::needs_you::NEEDS_YOU_TOPIC;
use crate::crew::tests::review::support::{arc, crew};
use crate::crew::tests::support::harness::{Turn, brief, key};
use crate::crew::{HELD_LIFETIME_SECS, Stamper};
use crate::error::CoreError;
use crate::util::unix_now;

fn drain_needs_you_events(watch: &mut orbyn_host::shell::ShellWatch) -> usize {
    let mut count = 0;
    while let Ok(ev) = watch.events.try_recv() {
        if matches!(ev, ShellEvent::DataChanged { ref what } if what == NEEDS_YOU_TOPIC) {
            count += 1;
        }
    }
    count
}

async fn seed_could_not_start(w: &crate::crew::tests::support::harness::World) -> String {
    let (answer, error) = w
        .start(
            brief(json!({
                "engine": { "id": "ghost", "assigned_by": "lead" },
                "files": [{ "path": "docs/**", "mode": "write" }],
            })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    assert_eq!(w.task(&id).state, "needs_person");
    id
}

#[tokio::test]
async fn version_is_deterministic_and_stale_dismiss_rejected() {
    let w = crew(arc(|_, _| Turn::Silent)).await;
    let id = seed_could_not_start(&w).await;
    let mut watch = w.core.shell.watch();

    let first = item_of(&w, NeedsYouKind::CouldNotStart, &id);
    let second = item_of(&w, NeedsYouKind::CouldNotStart, &id);
    assert_eq!(first.version, second.version);
    let version = first
        .version
        .clone()
        .expect("NeedsYouItem carries deterministic version");
    assert_eq!(version, format!("v1:could_not_start:{id}:{}", first.since));

    // Mismatched expected_version -> Stale (409), item remains visible.
    let err = w
        .core
        .crew_needs_you_dismiss_versioned(
            NeedsYouKind::CouldNotStart,
            &id,
            Some(&first.since),
            Some("v1:could_not_start:wrong:2026-01-01T00:00:00Z"),
            "user",
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Stale(_)), "{err:?}");
    assert_eq!(err.status(), 409);
    assert_eq!(items(&w).len(), 1);
    assert_eq!(drain_needs_you_events(&mut watch), 0);

    // Mismatched expected_since -> Stale (409), item remains visible.
    let err = w
        .core
        .crew_needs_you_dismiss_versioned(
            NeedsYouKind::CouldNotStart,
            &id,
            Some("2020-01-01T00:00:00Z"),
            Some(&version),
            "user",
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Stale(_)), "{err:?}");
    assert_eq!(items(&w).len(), 1);

    // First client with matching tokens succeeds and emits DataChanged("crew:needs-you").
    let ok = w
        .core
        .crew_needs_you_dismiss_versioned(
            NeedsYouKind::CouldNotStart,
            &id,
            Some(&first.since),
            Some(&version),
            "user",
        )
        .unwrap();
    assert!(ok.dismissed);
    assert_eq!(items(&w).len(), 0);
    assert_eq!(drain_needs_you_events(&mut watch), 1);

    // Second client with the same tokens is rejected with Stale (409).
    let err = w
        .core
        .crew_needs_you_dismiss_versioned(
            NeedsYouKind::CouldNotStart,
            &id,
            Some(&first.since),
            Some(&version),
            "user",
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Stale(_)), "{err:?}");
    assert_eq!(err.status(), 409);

    // Missing item with expected_version is rejected with Stale (409), not silently ignored.
    let err = w
        .core
        .crew_needs_you_dismiss_versioned(
            NeedsYouKind::CouldNotStart,
            "sha256:vanished",
            Some("2026-01-01T00:00:00Z"),
            Some("v1:could_not_start:sha256:vanished:2026-01-01T00:00:00Z"),
            "user",
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Stale(_)), "{err:?}");
}

#[tokio::test]
async fn dismissal_never_approves_held_command_answers_bus_question_or_completes_task() {
    let w = crew(arc(|_, _| Turn::Silent)).await;
    let task_id = started_hanging(&w, "Guard dismissal boundary.").await;

    // 1. Held command cannot be dismissed via Needs You and stays held.
    let hold_id = crate::crew::fixtures::hold_command(
        &w.core,
        &task_id,
        std::path::Path::new("checkout"),
        "make release",
    );
    let hold_item = item_of(&w, NeedsYouKind::CommandApproval, &hold_id);
    assert!(matches!(
        w.core.crew_needs_you_dismiss_versioned(
            NeedsYouKind::CommandApproval,
            &hold_id,
            Some(&hold_item.since),
            hold_item.version.as_deref(),
            "user",
        ),
        Err(CoreError::Invalid(_))
    ));
    let held = w.core.autopilot_held().unwrap();
    let row = held.items.iter().find(|h| h.id == hold_id).unwrap();
    assert_eq!(row.state, AutopilotHeldState::Held);

    // 2. Worker bus question cannot be dismissed via Needs You and stays unanswered.
    let task = w.task(&task_id);
    let stamper = Stamper {
        crew_id: CrewId::new(task.crew_id.clone()).unwrap(),
        engine: CrewToken::new("claude").unwrap(),
        member: CrewMember::new("worker-01").unwrap(),
        now: CrewTimestamp::new("2026-11-12T10:01:00Z").unwrap(),
    };
    let q_msg = stamper
        .message(
            &json!({
                "to": "lead",
                "kind": "question",
                "body": "Should we rotate keys?",
            }),
            &CrewId::new(task.run_id.clone()).unwrap(),
            CrewRole::Worker,
        )
        .unwrap();
    let qid = q_msg.id.as_str().to_owned();
    w.core
        .store
        .add_crew_member_object(&task_id, &CrewObject::Message(q_msg))
        .unwrap();
    let q_item = item_of(&w, NeedsYouKind::TaskNeedsPerson, &task_id);
    assert!(matches!(
        w.core.crew_needs_you_dismiss_versioned(
            NeedsYouKind::TaskNeedsPerson,
            &task_id,
            Some(&q_item.since),
            q_item.version.as_deref(),
            "user",
        ),
        Err(CoreError::Invalid(_))
    ));
    let stored_q = w.core.store.crew_bus_question(&qid).unwrap().unwrap();
    assert!(
        !stored_q.answered,
        "dismissal must never answer a bus question"
    );

    // 3. Dismissing a CouldNotStart item never completes or mutates the task state.
    let refused_id = seed_could_not_start(&w).await;
    let refused_item = item_of(&w, NeedsYouKind::CouldNotStart, &refused_id);
    w.core
        .crew_needs_you_dismiss_versioned(
            NeedsYouKind::CouldNotStart,
            &refused_id,
            Some(&refused_item.since),
            refused_item.version.as_deref(),
            "user",
        )
        .unwrap();
    assert_eq!(
        w.task(&refused_id).state,
        "needs_person",
        "dismissal must never complete or move a task"
    );
}

#[tokio::test]
async fn held_command_expired_fails_closed_and_single_outcome_wins_with_events() {
    let w = crew(arc(|_, _| Turn::Silent)).await;
    let (lines, _answers) = tokio::sync::mpsc::unbounded_channel();
    w.core.shell.attach(lines);
    let task_id = started_hanging(&w, "Single outcome hold.").await;
    let mut watch = w.core.shell.watch();

    // Creating a hold emits DataChanged("crew:needs-you").
    let hold_id = crate::crew::fixtures::hold_command(
        &w.core,
        &task_id,
        std::path::Path::new("checkout"),
        "cargo publish",
    );
    assert!(
        drain_needs_you_events(&mut watch) >= 1,
        "creating a hold must emit crew:needs-you DataChanged"
    );

    // Expired hold fails closed (Gone / 410) on approve and deny.
    let expired_at = unix_now() + HELD_LIFETIME_SECS + 10;
    w.core
        .held_grant_for_test(&hold_id, "nonce-expired", expired_at);
    let approve_err = w
        .core
        .autopilot_approve_once_at(&hold_id, Some("nonce-expired"), expired_at)
        .await
        .unwrap_err();
    assert!(matches!(approve_err, CoreError::Gone(_)), "{approve_err:?}");
    let deny_err = w.core.autopilot_deny_held(&hold_id).unwrap_err();
    assert!(matches!(deny_err, CoreError::Gone(_)), "{deny_err:?}");

    // Second hold: Client 1 denies -> emits DataChanged; Client 2's deny/approve fails closed.
    let hold2 = crate::crew::fixtures::hold_command(
        &w.core,
        &task_id,
        std::path::Path::new("checkout"),
        "git push --force",
    );
    let _ = drain_needs_you_events(&mut watch);
    let now = unix_now();
    w.core.held_grant_for_test(&hold2, "nonce-client-2", now);

    // Client 1 wins with Deny.
    let denied = w.core.autopilot_deny_held(&hold2).unwrap();
    assert_eq!(denied.state, AutopilotHeldState::Denied);
    assert!(
        drain_needs_you_events(&mut watch) >= 1,
        "denying a hold must emit crew:needs-you DataChanged"
    );

    // Client 2's stale deny and stale approve both lose (409 InvalidTransition).
    let second_deny = w.core.autopilot_deny_held(&hold2).unwrap_err();
    assert!(
        matches!(second_deny, CoreError::InvalidTransition { .. }),
        "{second_deny:?}"
    );
    assert_eq!(second_deny.status(), 409);

    let second_approve = w
        .core
        .autopilot_approve_once_at(&hold2, Some("nonce-client-2"), now)
        .await
        .unwrap_err();
    assert!(
        matches!(second_approve, CoreError::InvalidTransition { .. }),
        "{second_approve:?}"
    );
    assert_eq!(second_approve.status(), 409);
}

#[tokio::test]
async fn bus_question_answer_emits_needs_you_data_changed_and_rejects_second_client() {
    let w = crew(arc(|_, _| Turn::Silent)).await;
    let task_id = started_hanging(&w, "Answer bus question.").await;
    let task = w.task(&task_id);
    let stamper = Stamper {
        crew_id: CrewId::new(task.crew_id.clone()).unwrap(),
        engine: CrewToken::new("claude").unwrap(),
        member: CrewMember::new("worker-01").unwrap(),
        now: CrewTimestamp::new("2026-11-12T10:01:00Z").unwrap(),
    };
    let q_msg = stamper
        .message(
            &json!({
                "to": "lead",
                "kind": "question",
                "body": "Use port 8080 or 9090?",
            }),
            &CrewId::new(task.run_id.clone()).unwrap(),
            CrewRole::Worker,
        )
        .unwrap();
    let qid = q_msg.id.as_str().to_owned();
    w.core
        .store
        .add_crew_member_object(&task_id, &CrewObject::Message(q_msg))
        .unwrap();

    let mut watch = w.core.shell.watch();
    let answered = w
        .core
        .crew_answer_bus_question(&qid, "Use 8080", "user")
        .await
        .unwrap();
    assert!(answered.message_id.starts_with("sha256:"));
    assert!(
        drain_needs_you_events(&mut watch) >= 1,
        "answering a bus question must emit crew:needs-you DataChanged"
    );

    // Second client trying to answer the same question gets Stale (409).
    let second = w
        .core
        .crew_answer_bus_question(&qid, "Use 9090", "user")
        .await
        .unwrap_err();
    assert!(matches!(second, CoreError::Stale(_)), "{second:?}");
    assert_eq!(second.status(), 409);
}
