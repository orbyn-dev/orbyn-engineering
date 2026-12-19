//! Checkout-revision and scenario-version rechecks inside the answer transaction.
use orbyn_contracts::{ComparisonChoice, ComparisonState};
use rusqlite::params;

use super::CoreError;
use super::comparison_tests::{add_project, answer, comparison, open, seed_scenario};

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
