//! R16 legacy and non-coded direct-message settlements: known exact durable reasons derive a code,
//! every other legacy/acquire/stop/restart/ordinary row stays absent. No migration; derived from
//! the durable status+reason. Visible reason text and statuses never change.

use orbyn_contracts::{
    CrewBotRole, DirectBotAction, DirectBotMessageStatus, ProjectCrewProfileState,
};

use super::direct;
use super::direct_failure_code::history_row;
use super::replay::{arc, lighthouse};
use crate::crew::tests::support::harness::{Turn, World};
use crate::store::NewDirectBotMessage;

fn save_profile(w: &World, project: &str) {
    let mut profile = direct::profile(
        project,
        ProjectCrewProfileState::Ready,
        vec![direct::bot(
            "builder",
            "Builder",
            CrewBotRole::Builder,
            true,
        )],
    );
    profile.max_parallel_bots = 1;
    w.core
        .store
        .save_project_crew_profile(&profile, "test")
        .unwrap();
}

#[tokio::test]
async fn legacy_and_other_settlements_are_absent_while_known_legacy_reasons_derive() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    save_profile(&w, &project);
    let seed = |client: &str, status: DirectBotMessageStatus, reason: Option<&str>| -> String {
        let (message, _) = w
            .core
            .store
            .begin_direct_bot_message(NewDirectBotMessage {
                thread_id: &w.lead,
                project_id: &project,
                bot_id: "builder",
                client_message_id: client,
                action: DirectBotAction::Send,
            })
            .unwrap();
        w.core
            .store
            .set_direct_bot_message(&message.id, status, None, None, reason)
            .unwrap();
        message.id
    };

    // Older rows that already carry one of the exact known durable reasons derive the same code
    // (there is no stored marker without a migration; classification is by durable reason).
    let known = [
        (
            "legacy-removed",
            DirectBotMessageStatus::Declined,
            "Removed before it started.",
            "removed_before_start",
        ),
        (
            "legacy-dispatch",
            DirectBotMessageStatus::Declined,
            "The message was not dispatched: legacy free-form detail.",
            "not_dispatched",
        ),
        (
            "legacy-unconfirmed",
            DirectBotMessageStatus::Uncertain,
            "The bot session did not confirm the run.",
            "run_unconfirmed",
        ),
    ];
    for (client, status, reason, code) in known {
        let id = seed(client, status, Some(reason));
        let row = w.core.store.direct_bot_message(&id).unwrap().unwrap();
        assert_eq!(row.reason.as_deref(), Some(reason), "{client}");
        assert_eq!(row.reason_code.as_deref(), Some(code), "{client}");
        let history = history_row(&w, &id);
        assert_eq!(history.reason.as_deref(), Some(reason), "{client}");
        assert_eq!(history.reason_code.as_deref(), Some(code), "{client}");
    }

    // Everything else — free-form/acquire failures, stop/stop-all/archive/restart settlements,
    // no-reason rows and ordinary queued/accepted/delivered rows — has no code.
    let absent = [
        (
            "legacy-free-form",
            DirectBotMessageStatus::Declined,
            Some("Legacy free-form refusal."),
        ),
        ("legacy-none", DirectBotMessageStatus::Declined, None),
        (
            "stop",
            DirectBotMessageStatus::Declined,
            Some("Stopped before this message started."),
        ),
        (
            "stop-all",
            DirectBotMessageStatus::Declined,
            Some("Stopped all bots before this message started."),
        ),
        (
            "archive",
            DirectBotMessageStatus::Declined,
            Some("Archived before this message started."),
        ),
        (
            "restart",
            DirectBotMessageStatus::Declined,
            Some("Interrupted before this message started."),
        ),
        (
            "restart-unconfirmed",
            DirectBotMessageStatus::Uncertain,
            Some("Interrupted before the run was confirmed."),
        ),
        (
            "stopped-unconfirmed",
            DirectBotMessageStatus::Uncertain,
            Some("Stopped before the run was confirmed."),
        ),
        ("queued", DirectBotMessageStatus::Queued, None),
        ("accepted", DirectBotMessageStatus::Accepted, None),
        ("delivered", DirectBotMessageStatus::Delivered, None),
    ];
    for (client, status, reason) in absent {
        let id = seed(client, status, reason);
        let row = w.core.store.direct_bot_message(&id).unwrap().unwrap();
        assert_eq!(row.status, status, "{client}");
        assert_eq!(row.reason.as_deref(), reason, "{client}");
        assert_eq!(row.reason_code, None, "{client}");
        let history = history_row(&w, &id);
        assert_eq!(history.reason.as_deref(), reason, "{client}");
        assert_eq!(history.reason_code, None, "{client}");
    }
}
