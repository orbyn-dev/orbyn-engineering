//! Audited Counterexamples DELETE guards.
use orbyn_contracts::ComparisonState;
use rusqlite::params;

use super::comparison_tests::{add_project, comparison};
use super::{CoreError, open};

#[test]
fn deleting_a_comparison_requires_a_settled_unbound_record() {
    let (dir, store) = open();
    let project = add_project(&store, &dir, "Trusted", true);
    for (id, state) in [
        ("cmp-open", ComparisonState::AwaitingDecision),
        ("cmp-deferred", ComparisonState::Deferred),
    ] {
        let mut record = comparison(&project, id);
        record.state = state;
        store.counterexample_insert_comparison(&record).unwrap();
        assert!(matches!(
            store.counterexample_delete_comparison(&project, id),
            Err(CoreError::Invalid(_))
        ));
    }
    let mut bound = comparison(&project, "cmp-bound");
    bound.state = ComparisonState::NoQuestion;
    store.counterexample_insert_comparison(&bound).unwrap();
    let at = "2026-12-16T01:00:00Z";
    store
        .writer()
        .execute(
            "INSERT INTO crew_reality_runs
             (id, project_id, title, requirement, base_revision, fixture_digest, criteria_json,
              time_budget_secs, spend_budget_cents, status, winning_candidate_id,
              trade_off_summary, created_by, created_at, updated_at)
             VALUES (?1, ?2, 'Reality', 'Keep identity', 'base', 'fixture', '{}', 60, 100,
                     'proposed', NULL, '', 'person', ?3, ?3)",
            params!["reality-1", project, at],
        )
        .unwrap();
    store
        .writer()
        .execute(
            "INSERT INTO crew_counterexample_reality_bindings
             (comparison_id, project_id, reality_run_id, state, binding_digest, record,
              created_at, updated_at)
             VALUES (?1, ?2, 'reality-1', 'bound', 'digest', '{}', ?3, ?3)",
            params!["cmp-bound", project, at],
        )
        .unwrap();
    assert!(matches!(
        store.counterexample_delete_comparison(&project, "cmp-bound"),
        Err(CoreError::Invalid(_))
    ));
    let mut free = comparison(&project, "cmp-free");
    free.state = ComparisonState::NoQuestion;
    store.counterexample_insert_comparison(&free).unwrap();
    store
        .counterexample_delete_comparison(&project, "cmp-free")
        .unwrap();
    assert!(matches!(
        store.counterexample_comparison(&project, "cmp-free"),
        Err(CoreError::NotFound(_))
    ));
}
