use super::*;
use crate::crew::bot_drain::BotDrainScheduler;
use crate::crew::channel_router::{ThreadChannelService, tests::ready_profile};
use std::sync::Arc;

fn sender() -> (ThreadChannelService, ProjectCrewProfile, DirectCaller) {
    let scheduler = Arc::new(BotDrainScheduler::new());
    let service = ThreadChannelService::new(scheduler.clone());
    let profile = ready_profile();
    let (task, _, _) = service
        .dispatch_bot_delegation("parent", &profile, &profile.roster[0], "work", vec![], 0)
        .unwrap();
    scheduler.try_acquire("parent", "builder", 4).unwrap();
    let active = scheduler.grant_execution("parent", "builder").unwrap();
    service.sync_bot_executing("parent", "builder", &active, "child", None, vec![], None);
    let proof = DirectCaller {
        channel: "parent".into(),
        worker: "child".into(),
        run: "run".into(),
        sender: "builder".into(),
        task,
        recipient: "reviewer".into(),
    };
    (service, profile, proof)
}

fn origin() -> DelegationOrigin {
    DelegationOrigin::Bot {
        bot_id: "builder".into(),
    }
}

#[test]
fn channel_handoff_only_on_committed_enqueue_and_never_in_snapshots() {
    let (service, profile, caller) = sender();
    let mut events = service.subscribe();
    let dispatch = |caller| {
        service.dispatch_bot_delegation_with_id(
            "helper".into(),
            "parent",
            &profile,
            &profile.roster[1],
            "private instruction",
            vec![],
            1,
            origin(),
            Some("run".into()),
            false,
            caller,
        )
    };
    let (_, snap, _) = dispatch(Some(caller.clone())).unwrap();
    assert_eq!(snap.state, BotSessionState::Queued);
    let update = events.try_recv().unwrap();
    assert_eq!(update.thread_id, "parent");
    assert_eq!(
        serde_json::to_value(update.handoff).unwrap(),
        serde_json::json!({
            "task_id": "helper", "sender_bot_id": "builder", "recipient_bot_id": "reviewer",
            "attempt_id": "helper"
        })
    );
    let snapshot = serde_json::to_value(service.snapshot_event("parent")).unwrap();
    assert!(snapshot.get("handoff").is_none());
    let old: orbyn_contracts::ThreadChannelEvent = serde_json::from_value(snapshot).unwrap();
    assert!(old.handoff.is_none());
    dispatch(Some(caller)).unwrap();
    assert!(events.try_recv().unwrap().handoff.is_none());
    service.notify_goal("parent");
    assert!(events.try_recv().unwrap().handoff.is_none());
    assert!(
        service
            .dispatch_bot_delegation_with_id(
                "failed".into(),
                "parent",
                &profile,
                &profile.roster[1],
                "invalid",
                vec![],
                2,
                origin(),
                Some("run".into()),
                false,
                None,
            )
            .is_err()
    );
    assert!(events.try_recv().is_err());
}

#[test]
fn channel_handoff_requires_exact_active_pair_and_authenticated_origin() {
    let (service, profile, proof) = sender();
    let mut events = service.subscribe();
    for (index, origin) in [
        DelegationOrigin::Human,
        DelegationOrigin::ChiefOfStaff,
        origin(),
    ]
    .into_iter()
    .enumerate()
    {
        service
            .dispatch_bot_delegation_with_origin(
                "parent",
                &profile,
                &profile.roster[1],
                "work",
                vec![],
                1,
                origin,
                Some(format!("run-{index}")),
            )
            .unwrap();
        assert!(events.try_recv().unwrap().handoff.is_none());
    }
    let threads = service.threads.lock().unwrap();
    let record = threads.get("parent").unwrap();
    let check = |proof: DirectCaller, origin: DelegationOrigin| {
        assert!(
            proof
                .queued(record, &origin, &profile.roster[1], "helper", Some("run"))
                .is_none()
        );
    };
    check(proof.clone(), DelegationOrigin::Human);
    check(proof.clone(), DelegationOrigin::ChiefOfStaff);
    check(
        DirectCaller {
            worker: "other".into(),
            ..proof.clone()
        },
        origin(),
    );
    check(
        DirectCaller {
            task: "expired".into(),
            ..proof.clone()
        },
        origin(),
    );
    check(
        DirectCaller {
            run: "expired".into(),
            ..proof.clone()
        },
        origin(),
    );
    check(
        DirectCaller {
            channel: "other".into(),
            ..proof.clone()
        },
        origin(),
    );
    check(
        DirectCaller {
            recipient: "other".into(),
            ..proof.clone()
        },
        origin(),
    );
    check(
        DirectCaller {
            worker: String::new(),
            ..proof.clone()
        },
        origin(),
    );
    assert!(
        DirectCaller {
            recipient: "builder".into(),
            ..proof
        }
        .queued(record, &origin(), &profile.roster[0], "helper", Some("run"))
        .is_none()
    );
}
