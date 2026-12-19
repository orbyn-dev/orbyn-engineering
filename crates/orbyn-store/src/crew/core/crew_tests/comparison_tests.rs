//! Four-version comparison storage: trust and audit, a bounded list, one open question, and
//! the atomic rule write that only choosing a behavior may record.

use orbyn_contracts::{
    ComparisonAnswer, ComparisonChoice, ComparisonClassification, ComparisonPairSelection,
    ComparisonState, CounterexampleComparison, CounterexampleFixture, DecisionEvidenceCheckKind,
    DecisionEvidenceResult, DecisionScopeKind, DecisionSourceKind, RecordDecisionRequest,
    RunnerIdentity, RunnerReply, RunnerSchedule, ScenarioCache, ScenarioItem, ScenarioStep,
};

use rusqlite::params;

use super::{CoreError, NewProject, Store};
use crate::testing::TempDir;

pub(super) fn open() -> (TempDir, Store) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    (dir, store)
}

pub(super) fn add_project(store: &Store, dir: &TempDir, name: &str, trusted: bool) -> String {
    let project = store
        .add_project(NewProject {
            path: &dir.path().join(format!("repo-{name}")).to_string_lossy(),
            name,
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    if trusted {
        store.trust_project(&project.id, "test").unwrap();
    }
    project.id
}

pub(super) fn comparison(project: &str, id: &str) -> CounterexampleComparison {
    let at = "2026-12-16T01:00:00Z".to_owned();
    CounterexampleComparison {
        id: id.into(),
        project_id: project.into(),
        scenario_id: "scenario-1".into(),
        scenario_version: 1,
        scenario_digest: "a".repeat(64),
        fixture: CounterexampleFixture::ReviewsSwitchIdentity,
        fixture_digest: "f".repeat(64),
        title: "Switching reviews keeps the detail".into(),
        items: vec![
            ScenarioItem {
                key: "old".into(),
                label: "#41".into(),
                title: "First layer".into(),
            },
            ScenarioItem {
                key: "new".into(),
                label: "#42".into(),
                title: "Second layer".into(),
            },
        ],
        revision: "e421c7aabbccdd".into(),
        runner: Some(RunnerIdentity {
            name: "fake-variant-runner".into(),
            version: "1".into(),
            digest: "r".repeat(64),
        }),
        question: Some("Which should happen when #42 is selected?".into()),
        elapsed_ms: 0,
        schedule: RunnerSchedule {
            id: 2,
            label: "reversed replies".into(),
            steps: vec![
                ScenarioStep::Open,
                ScenarioStep::Select { item: "old".into() },
                ScenarioStep::Select { item: "new".into() },
            ],
            cache: ScenarioCache::Cold,
            replies: vec![
                RunnerReply {
                    item: "new".into(),
                    hold_ms: 60,
                },
                RunnerReply {
                    item: "old".into(),
                    hold_ms: 1500,
                },
            ],
            seed: 7,
        },
        candidates: vec![],
        pair_selection: ComparisonPairSelection {
            pairs: vec![],
            executed: None,
            candidates: 2,
            overlapping_pairs: 1,
            skipped_unrelated: 0,
            truncated: false,
            exhaustive: false,
        },
        versions: vec![],
        classification: Some(ComparisonClassification::Clean),
        classification_reason: Some("Base, A, B and the combined candidate pass.".into()),
        interaction_claim: false,
        decision: None,
        state: ComparisonState::AwaitingDecision,
        answer: None,
        digest: "d".repeat(64),
        error: None,
        finding_id: None,
        thread_id: None,
        created_at: at.clone(),
        updated_at: at,
    }
}

/// Seeds the scenario version a comparison was admitted for, so the answer transaction's current-
/// scenario recheck has a row to read. The comparison record itself carries the digest/version.
pub(super) fn seed_scenario(
    store: &Store,
    project: &str,
    record: &CounterexampleComparison,
    status: &str,
) {
    store
        .writer()
        .execute(
            "INSERT INTO crew_counterexample_scenarios
             (id, project_id, version, record, digest, status, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                record.scenario_id,
                project,
                i64::from(record.scenario_version),
                "{}",
                record.scenario_digest,
                status,
                "2026-12-16T01:00:00Z",
            ],
        )
        .unwrap();
}

pub(super) fn answer(choice: ComparisonChoice) -> ComparisonAnswer {
    ComparisonAnswer {
        choice,
        reason: None,
        decided_at: "2026-12-16T01:05:00Z".into(),
        rule_decision_id: None,
        rule_summary: None,
    }
}

pub(super) fn rule_request(comparison: &CounterexampleComparison) -> RecordDecisionRequest {
    RecordDecisionRequest {
        domain: "product_behavior".into(),
        setting_key: Some("counterexample.reviews.switch-identity.v1".into()),
        title: comparison
            .question
            .clone()
            .unwrap_or_else(|| "Which behavior?".into()),
        rule_summary: "On the Switching reviews keeps the detail scenario, when #42 is selected: keep #41 visible with its own label until it arrives.".into(),
        choice_kind: "custom".into(),
        rationale: Some(format!("Chosen by the person from comparison {}.", comparison.id)),
        assumptions: Some(vec!["Derived from the recorded paired replay of two valid fixes.".into()]),
        invalidation_conditions: Some(vec!["Replay when the scenario or revision changes.".into()]),
        source_kind: Some(DecisionSourceKind::CounterexampleComparison),
        source_ref_id: Some(comparison.id.clone()),
        origin_revision: Some(comparison.revision.clone()),
        scopes: Some(vec![orbyn_contracts::CrewDecisionScopeInput {
            scope_kind: DecisionScopeKind::RepoPath,
            scope_value: "web/src/features/reviews/List.tsx".into(),
        }]),
    }
}

fn action(record: &orbyn_contracts::AuditEvent) -> &str {
    &record.action
}

#[test]
fn a_comparison_is_trusted_audited_bounded_and_read_back() {
    let (dir, store) = open();
    let project = add_project(&store, &dir, "Trusted", true);
    let other = add_project(&store, &dir, "Other", true);
    let untrusted = add_project(&store, &dir, "Untrusted", false);

    let record = comparison(&project, "cmp-1");
    store.counterexample_insert_comparison(&record).unwrap();
    let read = store.counterexample_comparison(&project, "cmp-1").unwrap();
    assert_eq!(read, record);
    assert_eq!(
        store.counterexample_comparisons(&project).unwrap(),
        vec![record.clone()]
    );
    assert!(store.counterexample_comparisons(&other).unwrap().is_empty());
    // Another project cannot read it; an untrusted project cannot write.
    assert!(matches!(
        store.counterexample_comparison(&other, "cmp-1"),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.counterexample_insert_comparison(&comparison(&untrusted, "cmp-2")),
        Err(CoreError::FolderUntrusted)
    ));
    // One audit row names the comparison and the project.
    let audit = store.list_audit(None, 100).unwrap();
    let row = audit
        .iter()
        .find(|row| action(row) == "crew.counterexamples.comparison.start")
        .expect("a comparison start audit row");
    assert_eq!(row.target, project);
    assert_eq!(row.detail["record"], "cmp-1");

    // Transitions are audited and do not rewrite a finished record.
    let settled = store
        .counterexample_transition_comparison(&project, "cmp-1", "comparison.finish", |row| {
            row.state = ComparisonState::NoQuestion;
            row.classification = Some(ComparisonClassification::Clean);
            Ok(())
        })
        .unwrap();
    assert_eq!(settled.state, ComparisonState::NoQuestion);
    assert_eq!(
        store
            .counterexample_comparison(&project, "cmp-1")
            .unwrap()
            .state,
        ComparisonState::NoQuestion
    );
    let unchanged = store
        .counterexample_transition_comparison(&project, "cmp-1", "comparison.finish", |_| Ok(()))
        .unwrap();
    assert_eq!(unchanged, settled);

    // The list is bounded and auto-pruned: adding another settled comparison removes the
    // oldest unbound one instead of wedging the project at the table cap.
    for index in 2..=100 {
        let mut settled = comparison(&project, &format!("cmp-{index}"));
        settled.state = ComparisonState::NoQuestion;
        store.counterexample_insert_comparison(&settled).unwrap();
    }
    let mut extra = comparison(&project, "cmp-101");
    extra.state = ComparisonState::NoQuestion;
    store.counterexample_insert_comparison(&extra).unwrap();
    let listed = store.counterexample_comparisons(&project).unwrap();
    assert_eq!(listed.len(), 100);
    assert!(listed.iter().any(|record| record.id == "cmp-100"));
    assert!(listed.iter().any(|record| record.id == "cmp-101"));
    assert!(!listed.iter().any(|record| record.id == "cmp-1"));
    assert!(
        store
            .list_audit(None, 200)
            .unwrap()
            .iter()
            .any(|row| action(row) == "crew.counterexamples.comparison.prune")
    );
}

#[test]
fn choosing_a_behavior_records_one_project_decision_in_the_same_commit() {
    let (dir, store) = open();
    let project = add_project(&store, &dir, "Trusted", true);
    let untrusted = add_project(&store, &dir, "Untrusted", false);
    let record = comparison(&project, "cmp-1");
    store.counterexample_insert_comparison(&record).unwrap();
    seed_scenario(&store, &project, &record, "active");

    let request = rule_request(&record);
    let (check_id, revision, digest) = (
        "counterexample:cmp-1",
        record.revision.as_str(),
        record.digest.clone(),
    );
    let saved = store
        .counterexample_answer_comparison(
            &project,
            "cmp-1",
            &record.digest,
            "comparison.choose",
            |row| {
                row.state = ComparisonState::Decided;
                row.answer = Some(answer(ComparisonChoice::ChooseFix2));
                Ok(())
            },
            Some(
                crate::crew::crew_counterexample_comparisons::ComparisonRuleWrite {
                    request: &request,
                    check_id,
                    tested_revision: revision,
                    config_digest: &digest,
                },
            ),
        )
        .unwrap();
    assert_eq!(saved.state, ComparisonState::Decided);
    assert_eq!(
        saved.answer.as_ref().map(|answer| answer.choice),
        Some(ComparisonChoice::ChooseFix2)
    );
    let decisions = store.list_decisions(&project).unwrap();
    assert_eq!(decisions.len(), 1, "exactly one project decision");
    let decision = &decisions[0];
    assert_eq!(decision.domain, "product_behavior");
    assert_eq!(
        decision.setting_key.as_deref(),
        Some("counterexample.reviews.switch-identity.v1")
    );
    let version = decision
        .current_version
        .as_ref()
        .expect("a current version");
    assert_eq!(version.choice_kind, "custom");
    assert_eq!(
        version.source_kind,
        DecisionSourceKind::CounterexampleComparison
    );
    assert_eq!(version.source_ref_id.as_deref(), Some("cmp-1"));
    assert_eq!(version.approved_by, "person");
    assert_eq!(
        saved.answer.as_ref().unwrap().rule_decision_id.as_deref(),
        Some(decision.id.as_str())
    );
    assert_eq!(
        saved.answer.as_ref().unwrap().rule_summary.as_deref(),
        Some(version.rule_summary.as_str())
    );
    let evidence = &version.evidence;
    assert_eq!(evidence.len(), 1);
    assert_eq!(
        evidence[0].check_kind,
        DecisionEvidenceCheckKind::CounterexampleComparison
    );
    assert_eq!(evidence[0].result, DecisionEvidenceResult::Pass);
    assert_eq!(evidence[0].check_id, "counterexample:cmp-1");
    assert_eq!(evidence[0].tested_revision, record.revision);
    assert!(
        version
            .scopes
            .iter()
            .any(|scope| scope.scope_kind == DecisionScopeKind::RepoPath)
    );

    // A second answer cannot overwrite the first, and a stale digest is refused.
    assert!(matches!(
        store.counterexample_answer_comparison(
            &project,
            "cmp-1",
            &record.digest,
            "comparison.choose",
            |row| {
                row.answer = Some(answer(ComparisonChoice::ChooseFix1));
                Ok(())
            },
            None,
        ),
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        store.counterexample_answer_comparison(
            &project,
            "cmp-1",
            "not-the-digest",
            "comparison.choose",
            |_| Ok(()),
            None,
        ),
        Err(CoreError::Stale(_))
    ));
    // An untrusted project cannot answer: insert is refused, so no row exists to answer.
    assert!(matches!(
        store.counterexample_insert_comparison(&comparison(&untrusted, "cmp-2")),
        Err(CoreError::FolderUntrusted)
    ));

    let audit = store.list_audit(None, 100).unwrap();
    assert!(
        audit
            .iter()
            .any(|row| row.action == "crew.counterexamples.comparison.choose")
    );
    // The decision records its own crew.decisions row.
    assert!(
        audit
            .iter()
            .any(|row| row.action.starts_with("crew.decisions."))
    );
}

#[test]
fn defer_and_dismiss_record_no_policy_and_the_question_can_be_answered_later() {
    let (dir, store) = open();
    let project = add_project(&store, &dir, "Trusted", true);
    let record = comparison(&project, "cmp-1");
    store.counterexample_insert_comparison(&record).unwrap();

    let deferred = store
        .counterexample_answer_comparison(
            &project,
            "cmp-1",
            &record.digest,
            "comparison.defer",
            |row| {
                row.state = ComparisonState::Deferred;
                row.answer = Some(answer(ComparisonChoice::DecideLater));
                Ok(())
            },
            None,
        )
        .unwrap();
    assert_eq!(deferred.state, ComparisonState::Deferred);
    assert!(store.list_decisions(&project).unwrap().is_empty());
    // Only choosing a behavior can carry a project decision; defer with a rule is refused.
    let request = rule_request(&record);
    let refused = store.counterexample_answer_comparison(
        &project,
        "cmp-1",
        &record.digest,
        "comparison.choose",
        |row| {
            row.state = ComparisonState::Decided;
            row.answer = Some(answer(ComparisonChoice::DecideLater));
            Ok(())
        },
        Some(
            crate::crew::crew_counterexample_comparisons::ComparisonRuleWrite {
                request: &request,
                check_id: "counterexample:cmp-1",
                tested_revision: &record.revision,
                config_digest: &record.digest,
            },
        ),
    );
    assert!(matches!(refused, Err(CoreError::Invalid(_))));
    assert!(store.list_decisions(&project).unwrap().is_empty());

    // Decide later leaves the question open: dismissing it is allowed and records no policy.
    let dismissed = store
        .counterexample_answer_comparison(
            &project,
            "cmp-1",
            &record.digest,
            "comparison.dismiss",
            |row| {
                row.state = ComparisonState::Dismissed;
                row.answer = Some(answer(ComparisonChoice::Dismiss));
                Ok(())
            },
            None,
        )
        .unwrap();
    assert_eq!(dismissed.state, ComparisonState::Dismissed);
    assert!(store.list_decisions(&project).unwrap().is_empty());
    let audit = store.list_audit(None, 100).unwrap();
    assert!(
        audit
            .iter()
            .any(|row| row.action == "crew.counterexamples.comparison.defer")
    );
    assert!(
        audit
            .iter()
            .any(|row| row.action == "crew.counterexamples.comparison.dismiss")
    );
}

#[test]
fn a_comparison_left_running_is_inconclusive_after_restart() {
    let dir = TempDir::new();
    let path = dir.path().join("orbyn.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    let project = add_project(&store, &dir, "Trusted", true);
    let mut record = comparison(&project, "cmp-running");
    record.state = ComparisonState::Running;
    store.counterexample_insert_comparison(&record).unwrap();
    drop(store);
    let store = Store::open(&path, "epoch-b").unwrap();
    let after = store
        .counterexample_comparison(&project, "cmp-running")
        .unwrap();
    assert_eq!(after.state, ComparisonState::Inconclusive);
    assert!(after.error.unwrap().contains("restarted"));
}

#[test]
fn choosing_a_behavior_rechecks_the_current_scenario_inside_the_answer_commit() {
    let (dir, store) = open();
    let project = add_project(&store, &dir, "Trusted", true);
    let record = comparison(&project, "cmp-stale");
    store.counterexample_insert_comparison(&record).unwrap();
    seed_scenario(&store, &project, &record, "retired");
    let request = rule_request(&record);
    let refused = store.counterexample_answer_comparison(
        &project,
        "cmp-stale",
        &record.digest,
        "comparison.choose",
        |row| {
            row.state = ComparisonState::Decided;
            row.answer = Some(answer(ComparisonChoice::ChooseFix2));
            Ok(())
        },
        Some(
            crate::crew::crew_counterexample_comparisons::ComparisonRuleWrite {
                request: &request,
                check_id: "counterexample:cmp-stale",
                tested_revision: &record.revision,
                config_digest: &record.digest,
            },
        ),
    );
    assert!(matches!(refused, Err(CoreError::Stale(_))), "{refused:?}");
    assert!(store.list_decisions(&project).unwrap().is_empty());
    let after = store
        .counterexample_comparison(&project, "cmp-stale")
        .unwrap();
    assert_eq!(after.state, ComparisonState::AwaitingDecision);
    assert!(after.answer.is_none());
}

#[test]
fn open_questions_are_never_pruned_at_the_comparison_cap() {
    let (dir, store) = open();
    let project = add_project(&store, &dir, "Trusted", true);
    let mut open = comparison(&project, "cmp-open");
    open.state = ComparisonState::AwaitingDecision;
    store.counterexample_insert_comparison(&open).unwrap();
    let mut deferred = comparison(&project, "cmp-deferred");
    deferred.state = ComparisonState::Deferred;
    store.counterexample_insert_comparison(&deferred).unwrap();
    for index in 0..98 {
        let mut settled = comparison(&project, &format!("cmp-settled-{index}"));
        settled.state = ComparisonState::NoQuestion;
        store.counterexample_insert_comparison(&settled).unwrap();
    }
    let mut fresh = comparison(&project, "cmp-fresh");
    fresh.state = ComparisonState::NoQuestion;
    store.counterexample_insert_comparison(&fresh).unwrap();
    assert!(
        store
            .counterexample_comparison(&project, "cmp-open")
            .is_ok()
    );
    assert!(
        store
            .counterexample_comparison(&project, "cmp-deferred")
            .is_ok()
    );
    assert!(
        store
            .counterexample_comparison(&project, "cmp-settled-0")
            .is_err()
    );
    assert_eq!(
        store.counterexample_comparisons(&project).unwrap().len(),
        100
    );
    let all_open = add_project(&store, &dir, "Open", true);
    for index in 0..100 {
        let mut open = comparison(&all_open, &format!("cmp-open-{index}"));
        open.state = ComparisonState::AwaitingDecision;
        store.counterexample_insert_comparison(&open).unwrap();
    }
    let mut fresh = comparison(&all_open, "cmp-new");
    fresh.state = ComparisonState::NoQuestion;
    assert!(matches!(
        store.counterexample_insert_comparison(&fresh),
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(
        store.counterexample_comparisons(&all_open).unwrap().len(),
        100
    );
}
