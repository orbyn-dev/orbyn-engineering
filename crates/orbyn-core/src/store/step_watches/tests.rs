use super::*;
use crate::store::tests::{fixture, thread_in};
use orbyn_contracts::{
    CrewPlanStepRef, PullRequest, SessionPlan, SessionPlanStep, UpdateSessionPlan, UpdateThread,
};

fn card(store: &Store, thread: &str) -> StepWatch {
    let project = store.thread(thread).unwrap().project_id;
    StepWatch {
        id: new_id(),
        thread_id: thread.into(),
        repo_id: project.clone(),
        project_id: project,
        number: 7,
        device: "desktop".into(),
        created_at: now(),
        updated_at: now(),
        last_checked_at: None,
        failed_at: None,
        recovered_at: None,
        active: true,
        needs_you: false,
        status: "waiting".into(),
        coverage: "waiting".into(),
        head: None,
        checks: vec![],
        step: None,
        step_title: None,
    }
}

fn linked(store: &Store, thread: &str) -> StepWatch {
    let card = card(store, thread);
    let pull: PullRequest = serde_json::from_value(serde_json::json!({
        "number":7,"state":"open","title":"CSV","url":"https://github.com/org/repo/pull/7",
        "head":"csv","base":"main","author":null
    }))
    .unwrap();
    store.link_pull(thread, &card.repo_id, &pull).unwrap();
    card
}

#[test]
fn only_one_owner_of_a_linked_pr_and_unlink_fences_an_inflight_read() {
    let f = fixture();
    let s = &f.store;
    assert!(s.begin_step_watch(card(s, &f.thread), "repo").is_err());
    let card = linked(s, &f.thread);
    let repo = &card.repo_id;
    s.watch_pull(&f.thread, repo, 7).unwrap();
    assert!(s.begin_step_watch(card.clone(), "repo").is_err());
    s.unwatch_pull(&f.thread, repo, 7).unwrap();
    s.begin_step_watch(card.clone(), "repo").unwrap();
    assert!(s.watch_pull(&f.thread, repo, 7).is_err());
    assert_eq!(
        s.begin_step_watch(linked(s, &f.thread), "repo").unwrap(),
        card
    );
    let old = s.step_observation(&f.thread, repo, 7).unwrap();
    s.unlink_pull(&f.thread, repo, 7).unwrap();
    assert!(s.record_step_watch(old).is_err());
    assert!(s.observations_due().unwrap().is_empty());
    assert_eq!(
        s.step_cards(Some(repo), None, None).unwrap()[0].status,
        "stopped"
    );
}

#[test]
fn plan_edits_atomically_pause_only_the_bound_watch_and_reject_replays() {
    let f = fixture();
    let s = &f.store;
    let mut card = linked(s, &f.thread);
    let plan = SessionPlan {
        id: String::new(),
        title: "Export".into(),
        markdown: "private text".into(),
        constraints: "local".into(),
        steps: vec![SessionPlanStep {
            id: "csv".into(),
            title: "Verify CSV".into(),
            completed: false,
            depends_on: None,
            acceptance: None,
            evidence: None,
        }],
    };
    let first = s
        .update_session_plan(
            &f.thread,
            &UpdateSessionPlan {
                expected_revision: 0,
                plan: Some(plan),
            },
        )
        .unwrap();
    let step = CrewPlanStepRef {
        source_thread_id: f.thread.clone(),
        plan_id: first.plan.as_ref().unwrap().id.clone(),
        step_id: "csv".into(),
        revision: 1,
    };
    card.step = Some(step.clone());
    assert_eq!(
        s.begin_step_watch(card.clone(), "repo")
            .unwrap()
            .step_title
            .as_deref(),
        Some("Verify CSV")
    );
    let other = thread_in(s, &card.project_id);
    let mut wrong = linked(s, &other);
    wrong.step = Some(step.clone());
    assert!(s.begin_step_watch(wrong, "repo").is_err());
    s.begin_step_watch(linked(s, &other), "repo").unwrap();
    let pending = s.step_observation(&f.thread, &card.repo_id, 7).unwrap();
    s.update_session_plan(
        &f.thread,
        &UpdateSessionPlan {
            expected_revision: 1,
            plan: first.plan,
        },
    )
    .unwrap();
    assert!(s.record_step_watch(pending).is_err());
    assert_eq!(s.observations_due().unwrap().len(), 1);
    let needs = s.step_cards(None, None, None).unwrap();
    assert_eq!(needs.len(), 1);
    assert_eq!(needs[0].coverage, "stale");
    assert!(
        !serde_json::to_string(&needs)
            .unwrap()
            .contains("private text")
    );
    assert!(s.begin_step_watch(card.clone(), "repo").is_err());
    card.id = new_id();
    card.step = Some(CrewPlanStepRef {
        revision: 2,
        ..step
    });
    s.begin_step_watch(card, "repo").unwrap();
    assert_eq!(s.observations_due().unwrap().len(), 2);
    assert!(s.step_cards(None, None, None).unwrap().is_empty());
}

#[test]
fn committed_but_undelivered_snapshot_resumes_once_and_red_to_red_has_one_current_card() {
    let f = fixture();
    let s = &f.store;
    let card = linked(s, &f.thread);
    let repo = &card.repo_id;
    s.begin_step_watch(card.clone(), "repo").unwrap();
    let mut row = s.step_observation(&f.thread, repo, 7).unwrap();
    row.card.head = Some("a".repeat(40));
    row.card.status = "failing".into();
    row.card.needs_you = true;
    let late = row.clone();
    s.record_step_watch(row).unwrap();
    assert!(s.record_step_watch(late).is_err());
    drop(f.store);
    let s = Store::open(&f.path, "restart").unwrap();
    let first = s.step_cards(None, None, None).unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(s.step_cards(None, None, None).unwrap(), first);
    assert!(s.step_cards(Some("other"), None, None).unwrap().is_empty());
    assert!(
        s.step_cards(Some(repo), None, Some("other"))
            .unwrap()
            .is_empty()
    );
    let mut row = s.step_observation(&f.thread, repo, 7).unwrap();
    row.card.head = Some("b".repeat(40));
    let latest = s.record_step_watch(row).unwrap();
    assert_ne!(latest.id, card.id);
    assert_eq!(s.step_cards(None, None, None).unwrap(), [latest]);
    let history = s.step_cards(Some(repo), None, None).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].status, "superseded");
    let patch = UpdateThread {
        archived: Some(true),
        ..Default::default()
    };
    s.update_thread(&f.thread, &patch, "person").unwrap();
    assert!(s.step_cards(None, None, None).unwrap().is_empty());
    assert!(s.observations_due().unwrap().is_empty());
}

#[test]
fn revoked_trust_hides_cards_and_prohibits_new_observations() {
    let f = fixture();
    let s = &f.store;
    let card = linked(s, &f.thread);
    s.begin_step_watch(card.clone(), "repo").unwrap();
    let row = s.step_observation(&f.thread, &card.repo_id, 7).unwrap();
    s.writer()
        .execute(
            "UPDATE projects SET trusted=0 WHERE id=?1",
            [&card.project_id],
        )
        .unwrap();
    assert!(s.observation_current(&row).is_err());
    assert!(s.record_step_watch(row).is_err());
    assert!(
        s.step_cards(Some(&card.project_id), None, None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn removing_a_secondary_repo_does_not_transfer_its_watch_to_the_primary() {
    use crate::store::{project_repos::RepoRecord, thread_repos::ThreadRepoRecord};
    let f = fixture();
    let s = &f.store;
    let primary = linked(s, &f.thread);
    s.begin_step_watch(primary.clone(), "primary").unwrap();
    let repo = RepoRecord {
        id: "second".into(),
        project_id: primary.project_id.clone(),
        path: "/second".into(),
        name: "second".into(),
        trusted: true,
        is_git: true,
        managed: false,
        clone_state: None,
        clone_message: None,
    };
    s.repo_insert(&repo, &now()).unwrap();
    s.thread_repo_insert(
        &ThreadRepoRecord {
            thread_id: f.thread.clone(),
            repo_id: repo.id.clone(),
            position: 1,
            name: repo.name,
            branch: "work".into(),
            base_branch: Some("main".into()),
            worktree_path: repo.path,
        },
        &now(),
    )
    .unwrap();
    let pull = s
        .linked_pulls(&f.thread, &primary.repo_id)
        .unwrap()
        .remove(0);
    s.link_pull(&f.thread, &repo.id, &pull).unwrap();
    let mut secondary = card(s, &f.thread);
    secondary.repo_id.clone_from(&repo.id);
    s.begin_step_watch(secondary, "secondary").unwrap();
    let late = s.step_observation(&f.thread, &repo.id, 7).unwrap();
    assert_eq!(s.observations_due().unwrap().len(), 2);
    s.repo_delete(&repo.id).unwrap();
    assert!(s.record_step_watch(late).is_err());
    let rows = s.step_cards(Some(&primary.project_id), None, None).unwrap();
    assert_eq!(rows, [primary]);
}

#[test]
fn stale_plan_card_closes_when_the_link_closes_or_merges_without_settling() {
    for state in ["closed", "merged"] {
        let f = fixture();
        let s = &f.store;
        let mut watch = linked(s, &f.thread);
        let attached = s
            .update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision: 0,
                    plan: Some(SessionPlan {
                        id: String::new(),
                        title: "Plan".into(),
                        markdown: "Steps".into(),
                        constraints: String::new(),
                        steps: vec![SessionPlanStep {
                            id: "A".into(),
                            title: "Check".into(),
                            completed: false,
                            depends_on: None,
                            acceptance: None,
                            evidence: None,
                        }],
                    }),
                },
            )
            .unwrap();
        watch.step = Some(CrewPlanStepRef {
            source_thread_id: f.thread.clone(),
            plan_id: attached.plan.unwrap().id,
            step_id: "A".into(),
            revision: attached.revision,
        });
        let repo = watch.repo_id.clone();
        s.begin_step_watch(watch, "repo").unwrap();
        let late = s.step_observation(&f.thread, &repo, 7).unwrap();
        s.update_session_plan(
            &f.thread,
            &UpdateSessionPlan {
                expected_revision: 1,
                plan: None,
            },
        )
        .unwrap();
        assert_eq!(s.step_cards(None, None, None).unwrap()[0].coverage, "stale");
        assert!(s.observations_due().unwrap().is_empty());
        let mut pull = s.linked_pulls(&f.thread, &repo).unwrap().remove(0);
        pull.state = state.into();
        s.link_pull(&f.thread, &repo, &pull).unwrap();
        assert!(s.record_step_watch(late).is_err());
        assert!(s.step_cards(None, None, None).unwrap().is_empty());
        let cards = s.step_cards(Some(&repo), None, None).unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].status, "closed");
        assert!(!cards[0].active);
        assert!(cards[0].recovered_at.is_none());
        assert!(
            s.thread(&f.thread)
                .unwrap()
                .lifecycle
                .is_none_or(|l| l.settled_at.is_none())
        );
    }
}
