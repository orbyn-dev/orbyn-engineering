//! Exercise real local Git refs, the scoped merge lane and the existing fixture forge.
use crate::crew::goal_delivery::{DeliveryOutcome, Destination, GoalGrant};
use crate::crew::tests::forge::merge::{NOW, fake, setup};
use crate::crew::tests::forge::merge_queue::passed;
use crate::error::CoreError;
use crate::source_control::forge::{crew::CrewRepository, with_crew_fixture};

#[tokio::test]
async fn goal_draft_is_created_once_for_the_reviewed_commit_without_a_merge_entry() {
    let s = setup().await;
    let (state, fixture) = fake(&s).await;
    let head = state.lock().unwrap().head.clone();
    state.lock().unwrap().source = format!("crew/goal-invoice-{head}");
    let grant = GoalGrant::fixture("invoice", &head, &|| Ok(()));
    let dest = Destination {
        repo: CrewRepository::from_remote(&s.remote.path().to_string_lossy()).unwrap(),
        root: s.w.repo.clone(),
        target: s.target.branch.clone(),
    };
    with_crew_fixture(fixture, async {
        assert!(
            dest.publish_draft(&GoalGrant::fixture("invoice", &head, &|| Err(
                CoreError::Invalid("stopped".into())
            )))
            .await
            .is_err()
        );
        assert_eq!(state.lock().unwrap().creates, 0);
        // An ambiguous create is reconciled by source and target, never replayed.
        state.lock().unwrap().unknown_create = true;
        assert!(dest.publish_draft(&grant).await.is_err());
        state.lock().unwrap().unknown_create = false;
        for _ in 0..2 {
            assert!(matches!(
                dest.publish_draft(&grant).await.unwrap(),
                DeliveryOutcome::Confirmed(_)
            ));
        }
        state.lock().unwrap().head = "a".repeat(40);
        assert!(dest.publish_draft(&grant).await.is_err());
        let remote = state.lock().unwrap();
        assert_eq!((remote.creates, remote.merges), (1, 0));
        assert!(remote.create_args.iter().any(|a| a == "--draft"));
        assert!(s.w.core.store.crew_forge_merge(&s.task).unwrap().is_none());
    })
    .await;
}

#[tokio::test]
async fn goal_merge_holds_for_ci_then_confirms_the_combined_revision() {
    let s = setup().await;
    let (state, fixture) = fake(&s).await;
    let head = state.lock().unwrap().head.clone();
    let grant = GoalGrant::fixture("invoice", &head, &|| Ok(()));
    state.lock().unwrap().source = grant.source(&s.task);
    let core = &s.w.core;
    let lead = core.store.thread(&s.w.lead).unwrap();
    core.require_goal_candidate(&lead, &s.task, &head).unwrap();
    assert!(
        core.require_goal_candidate(&lead, &s.task, &"0".repeat(40))
            .is_err()
    );
    with_crew_fixture(fixture, async {
        state.lock().unwrap().pending = true;
        let pending = core
            .deliver_goal_merge(&s.target, &s.w.lead, &s.task, &grant)
            .await
            .unwrap();
        assert!(matches!(pending, DeliveryOutcome::Pending(_)));
        assert_eq!(state.lock().unwrap().merges, 0);
        state.lock().unwrap().pending = false;
        // Ordinary drains, even scoped to this lead, must never use the earlier grant.
        assert!(
            core.crew_process_forge_merges(&s.target, NOW)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            core.process_forge_merges_for(&s.target, Some(&s.w.lead), NOW)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            core.crew_queue_forge_merge(&s.task, &s.target, NOW)
                .await
                .is_err()
        );
        let other = GoalGrant::fixture("different", &head, &|| Ok(()));
        assert!(
            core.deliver_goal_merge(&s.target, &s.w.lead, &s.task, &other)
                .await
                .is_err()
        );
        let revoked = GoalGrant::fixture("invoice", &head, &|| {
            Err(CoreError::Invalid("paused".into()))
        });
        assert!(
            core.deliver_goal_merge(&s.target, &s.w.lead, &s.task, &revoked)
                .await
                .is_err()
        );
        assert_eq!(state.lock().unwrap().merges, 0);
        let renewed = GoalGrant::fixture("invoice", &head, &|| Ok(()));
        let confirmed = core
            .deliver_goal_merge(&s.target, &s.w.lead, &s.task, &renewed)
            .await
            .unwrap();
        let combined = core
            .store
            .crew_forge_merge(&s.task)
            .unwrap()
            .unwrap()
            .combined
            .unwrap();
        let DeliveryOutcome::Confirmed(proof) = confirmed else {
            panic!("the same task should now have a merge receipt");
        };
        assert!(proof.contains(&head) && proof.contains(&combined));
        let remote = state.lock().unwrap();
        assert_eq!((remote.creates, remote.merges), (1, 1));
    })
    .await;
}

#[tokio::test]
async fn goal_merge_rejects_a_changed_forge_head_without_sending_a_merge() {
    let s = setup().await;
    let (state, fixture) = fake(&s).await;
    let head = state.lock().unwrap().head.clone();
    let grant = GoalGrant::fixture("invoice", &head, &|| Ok(()));
    state.lock().unwrap().source = grant.source(&s.task);
    state.lock().unwrap().head = "d".repeat(40);
    with_crew_fixture(fixture, async {
        assert!(
            s.w.core
                .deliver_goal_merge(&s.target, &s.w.lead, &s.task, &grant)
                .await
                .is_err()
        );
        assert_eq!(state.lock().unwrap().merges, 0);
    })
    .await;
}

#[tokio::test]
async fn dormant_goal_intent_does_not_block_an_unrelated_ordinary_queue_entry() {
    let s = setup().await;
    let earlier = passed(&s.w, &["src/**"], "An independent change.").await;
    let core = &s.w.core;
    let candidate = core
        .store
        .crew_results(&earlier)
        .unwrap()
        .pop()
        .unwrap()
        .commit
        .unwrap();
    let grant = GoalGrant::fixture("invoice", candidate.as_str(), &|| Ok(()));
    let (state, fixture) = fake(&s).await;
    with_crew_fixture(fixture, async {
        core.queue_forge_intent(&earlier, &s.target, NOW - 1, Some(&grant))
            .await
            .unwrap();
        core.crew_queue_forge_merge(&s.task, &s.target, NOW)
            .await
            .unwrap();
        state.lock().unwrap().pending = true;
        core.crew_process_forge_merges(&s.target, NOW + 1)
            .await
            .unwrap();
        let untouched = core.store.crew_forge_merge(&earlier).unwrap().unwrap();
        assert_eq!(untouched.phase, crate::store::ForgePhase::Prepared);
        let remote = state.lock().unwrap();
        assert_eq!(remote.creates, 1);
        assert_eq!(remote.merges, 0);
        assert!(remote.create_args.iter().any(|arg| arg == &remote.source));
    })
    .await;
}

#[tokio::test]
async fn goal_authority_revoked_after_publication_prevents_merge_and_later_queue_replay() {
    let s = setup().await;
    let (state, fixture) = fake(&s).await;
    let head = state.lock().unwrap().head.clone();
    let live = || {
        if state.lock().unwrap().published {
            return Err(CoreError::Invalid("The goal was stopped.".into()));
        }
        Ok(())
    };
    let grant = GoalGrant::fixture("invoice", &head, &live);
    state.lock().unwrap().source = grant.source(&s.task);
    with_crew_fixture(fixture, async {
        assert!(
            s.w.core
                .deliver_goal_merge(&s.target, &s.w.lead, &s.task, &grant)
                .await
                .is_err()
        );
        s.w.core
            .crew_process_forge_merges(&s.target, NOW)
            .await
            .unwrap();
        let remote = state.lock().unwrap();
        assert_eq!((remote.creates, remote.merges), (1, 0));
    })
    .await;
}

#[tokio::test]
async fn failed_goal_ci_is_a_hold_not_a_transient_wait() {
    let s = setup().await;
    let (state, fixture) = fake(&s).await;
    let head = state.lock().unwrap().head.clone();
    let grant = GoalGrant::fixture("invoice", &head, &|| Ok(()));
    state.lock().unwrap().source = grant.source(&s.task);
    let failing: crate::crew::tests::forge::merge::Fake =
        std::sync::Arc::new(move |forge, cwd, args| {
            let response = fixture(forge, cwd, args)?;
            if args
                .get(1)
                .is_some_and(|path| path.contains("/check-runs?"))
            {
                return Ok(response.replace("\"success\"", "\"failure\""));
            }
            Ok(response)
        });
    with_crew_fixture(failing, async {
        let outcome =
            s.w.core
                .deliver_goal_merge(&s.target, &s.w.lead, &s.task, &grant)
                .await
                .unwrap();
        assert!(matches!(outcome, DeliveryOutcome::Held(_)));
        assert_eq!(state.lock().unwrap().merges, 0);
    })
    .await;
}
