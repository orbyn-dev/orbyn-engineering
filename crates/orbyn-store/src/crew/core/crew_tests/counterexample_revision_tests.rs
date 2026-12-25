//! Checkout-revision and scenario-version rechecks inside the answer transaction.
use std::sync::atomic::{AtomicBool, Ordering};

use orbyn_contracts::{ComparisonChoice, ComparisonState};
use rusqlite::params;

use super::comparison_tests::{add_project, answer, comparison, rule_request, seed_scenario};
use super::{CoreError, open};

#[test]
fn accepting_both_rechecks_the_current_scenario_version_and_digest_inside_the_commit() {
    for (id, mutation) in [
        (
            "cmp-accept-version",
            "UPDATE crew_counterexample_scenarios SET version = 2",
        ),
        (
            "cmp-accept-digest",
            "UPDATE crew_counterexample_scenarios SET digest = 'changed'",
        ),
    ] {
        let (dir, store) = open();
        let project = add_project(&store, &dir, "Trusted", true);
        let record = comparison(&project, id);
        store.counterexample_insert_comparison(&record).unwrap();
        seed_scenario(&store, &project, &record, "active");
        store
            .writer()
            .execute(
                &format!("{mutation} WHERE project_id = ?1 AND id = ?2"),
                params![project, record.scenario_id],
            )
            .unwrap();
        let refused = store.counterexample_answer_comparison(
            &project,
            id,
            &record.digest,
            "comparison.accept-both",
            |row| {
                row.state = ComparisonState::AcceptedBoth;
                row.answer = Some(answer(ComparisonChoice::AcceptBoth));
                Ok(())
            },
            None,
        );
        assert!(matches!(refused, Err(CoreError::Stale(_))), "{refused:?}");
        let after = store.counterexample_comparison(&project, id).unwrap();
        assert_eq!(after.state, ComparisonState::AwaitingDecision);
        assert!(after.answer.is_none());
    }
}

#[test]
fn the_answer_transaction_runs_the_checkout_recheck_before_writing() {
    let (dir, store) = open();
    let project = add_project(&store, &dir, "Trusted", true);
    let record = comparison(&project, "cmp-recheck");
    store.counterexample_insert_comparison(&record).unwrap();
    seed_scenario(&store, &project, &record, "active");
    let recheck = || {
        Err::<(), CoreError>(CoreError::Stale(
            "The checkout revision changed after this comparison.".into(),
        ))
    };
    let refused = store.counterexample_answer_comparison_checked(
        &project,
        "cmp-recheck",
        &record.digest,
        "comparison.accept-both",
        |row| {
            row.state = ComparisonState::AcceptedBoth;
            row.answer = Some(answer(ComparisonChoice::AcceptBoth));
            Ok(())
        },
        None,
        Some(&recheck),
    );
    assert!(matches!(refused, Err(CoreError::Stale(_))), "{refused:?}");
    let after = store
        .counterexample_comparison(&project, "cmp-recheck")
        .unwrap();
    assert_eq!(after.state, ComparisonState::AwaitingDecision);
    assert!(after.answer.is_none());
}

#[test]
fn every_choice_that_needs_current_evidence_runs_the_recheck_and_writes_nothing_on_refusal() {
    for (id, choice, state, action) in [
        (
            "cmp-choose-1",
            ComparisonChoice::ChooseFix1,
            ComparisonState::Decided,
            "comparison.choose",
        ),
        (
            "cmp-choose-2",
            ComparisonChoice::ChooseFix2,
            ComparisonState::Decided,
            "comparison.choose",
        ),
        (
            "cmp-accept-both",
            ComparisonChoice::AcceptBoth,
            ComparisonState::AcceptedBoth,
            "comparison.accept-both",
        ),
    ] {
        let (dir, store) = open();
        let project = add_project(&store, &dir, "Trusted", true);
        let record = comparison(&project, id);
        store.counterexample_insert_comparison(&record).unwrap();
        seed_scenario(&store, &project, &record, "active");
        let request = rule_request(&record);
        let rule = (matches!(
            choice,
            ComparisonChoice::ChooseFix1 | ComparisonChoice::ChooseFix2
        ))
        .then_some(
            crate::crew::crew_counterexample_comparisons::ComparisonRuleWrite {
                request: &request,
                check_id: "counterexample:cmp",
                tested_revision: &record.revision,
                config_digest: &record.digest,
            },
        );
        let recheck = || {
            Err::<(), CoreError>(CoreError::Stale(
                "The checkout revision changed after this comparison.".into(),
            ))
        };
        let refused = store.counterexample_answer_comparison_checked(
            &project,
            id,
            &record.digest,
            action,
            |row| {
                row.state = state;
                row.answer = Some(answer(choice));
                Ok(())
            },
            rule,
            Some(&recheck),
        );
        assert!(
            matches!(refused, Err(CoreError::Stale(_))),
            "{choice:?}: {refused:?}"
        );
        let after = store.counterexample_comparison(&project, id).unwrap();
        assert_eq!(after.state, ComparisonState::AwaitingDecision);
        assert!(after.answer.is_none());
        assert!(store.list_decisions(&project).unwrap().is_empty());
    }
}

#[test]
fn deferring_and_dismissing_do_not_run_the_checkout_recheck() {
    for (id, choice, state, action) in [
        (
            "cmp-defer",
            ComparisonChoice::DecideLater,
            ComparisonState::Deferred,
            "comparison.defer",
        ),
        (
            "cmp-dismiss",
            ComparisonChoice::Dismiss,
            ComparisonState::Dismissed,
            "comparison.dismiss",
        ),
    ] {
        let (dir, store) = open();
        let project = add_project(&store, &dir, "Trusted", true);
        let record = comparison(&project, id);
        store.counterexample_insert_comparison(&record).unwrap();
        let called = AtomicBool::new(false);
        let recheck = || {
            called.store(true, Ordering::SeqCst);
            Err::<(), CoreError>(CoreError::Stale(
                "The checkout revision changed after this comparison.".into(),
            ))
        };
        let saved = store
            .counterexample_answer_comparison_checked(
                &project,
                id,
                &record.digest,
                action,
                |row| {
                    row.state = state;
                    row.answer = Some(answer(choice));
                    Ok(())
                },
                None,
                Some(&recheck),
            )
            .unwrap();
        assert_eq!(saved.state, state);
        assert!(!called.load(Ordering::SeqCst), "{choice:?}");
        assert!(store.list_decisions(&project).unwrap().is_empty());
    }
}
