//! Crew tables: verified objects in, answer key kept apart, immutable rows, and migrations.

use crate::crew::lifecycle::Next;
use orbyn_contracts::{AnswerKey, Brief, CrewObject, CrewThreadMode};
use serde_json::Value;

use super::*;
use crate::testing::TempDir;

macro_rules! example {
    ($name:literal) => {
        include_str!(concat!(
            "../../../../../../docs/crew/protocol/schemas/examples/",
            $name,
            ".json"
        ))
    };
}
fn object(text: &str) -> CrewObject {
    CrewObject::parse(&serde_json::from_str::<Value>(text).unwrap()).unwrap()
}
fn brief() -> Brief {
    match object(example!("brief.valid.basic")) {
        CrewObject::Brief(brief) => brief,
        _ => unreachable!(),
    }
}
fn key() -> AnswerKey {
    match object(example!("answer-key.valid.basic")) {
        CrewObject::AnswerKey(key) => key,
        _ => unreachable!(),
    }
}
fn open() -> (TempDir, Store) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    (dir, store)
}
/// The exact `Invalid` sentence a store rule refuses with.
fn refused_invalid(error: CoreError) -> String {
    match error {
        CoreError::Invalid(message) => message,
        other => panic!("expected an Invalid refusal, got {other:?}"),
    }
}
/// A direct write the table itself refused: a constraint violation from a trigger or index, not any
/// error. The rule lives in the table, whatever the caller does, so there is no sentence to name.
fn refused_by_table(result: rusqlite::Result<usize>, what: &str) {
    match result {
        Err(rusqlite::Error::SqliteFailure(error, message)) => assert_eq!(
            error.code,
            rusqlite::ErrorCode::ConstraintViolation,
            "{what}: {message:?}"
        ),
        other => panic!("{what} was not refused by a table constraint: {other:?}"),
    }
}
/// A store write refused by a database constraint, through the store's own error variant.
fn refused_by_constraint(error: CoreError, what: &str) {
    match error {
        CoreError::Store(rusqlite::Error::SqliteFailure(code, message)) => assert_eq!(
            code.code,
            rusqlite::ErrorCode::ConstraintViolation,
            "{what}: {message:?}"
        ),
        other => panic!("{what}: expected a constraint refusal, got {other:?}"),
    }
}
/// A write refused because the row it expects is not there: a stale revision is a store row miss.
fn refused_stale_row(error: CoreError, what: &str) {
    match error {
        CoreError::Store(rusqlite::Error::QueryReturnedNoRows) => {}
        other => panic!("{what}: expected the absent row, got {other:?}"),
    }
}
fn task(store: &Store) -> String {
    store
        .create_crew_task(&brief(), &key(), "run-01")
        .unwrap()
        .id
}
fn columns(store: &Store, table: &str) -> Vec<String> {
    store
        .reader()
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap()
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}
#[test]
fn a_task_keeps_its_brief_key_and_every_object_the_run_produced() {
    let (_dir, store) = open();
    let id = task(&store);
    let row = store.crew_task(&id).unwrap().unwrap();
    assert_eq!(
        (
            row.state.as_str(),
            row.run_id.as_str(),
            row.crew_id.as_str()
        ),
        ("briefed", "run-01", "crew-01")
    );
    assert_eq!(store.crew_brief(&id).unwrap(), Some(brief()));
    assert_eq!(store.crew_answer_key(&id).unwrap(), Some(key()));

    let added = [
        example!("message.valid.question"),
        example!("lease.valid.granted"),
        example!("evidence.valid.test-pass"),
        example!("gate.valid.checks-by-code"),
        example!("result.valid.passed"),
    ];
    for text in added {
        store.add_crew_object(&id, &object(text)).unwrap();
        // Adding the same object again changes nothing.
        store.add_crew_object(&id, &object(text)).unwrap();
    }
    assert_eq!(store.crew_messages(&id).unwrap().len(), 1);
    assert_eq!(store.crew_leases(&id).unwrap().len(), 1);
    assert_eq!(store.crew_evidence(&id).unwrap().len(), 1);
    assert_eq!(store.crew_gates(&id).unwrap().len(), 1);
    let results = store.crew_results(&id).unwrap();
    assert_eq!(results.len(), 1);
    assert!(results[0].r#final);
    // Creating the task again returns it untouched.
    assert_eq!(
        store.create_crew_task(&brief(), &key(), "run-01").unwrap(),
        row
    );
}
/// H1: the brief a worker reads comes from a table with no place for the key.
#[test]
fn the_answer_key_lives_in_its_own_table() {
    let (_dir, store) = open();
    let id = task(&store);
    for text in [
        example!("message.valid.question"),
        example!("result.valid.passed"),
    ] {
        store.add_crew_object(&id, &object(text)).unwrap();
    }
    assert_eq!(columns(&store, "crew_briefs"), ["id", "body"]);
    let key = key();
    let secrets = [
        key.id.as_str().to_owned(),
        "protected_paths".to_owned(),
        "cargo test -p crew-demo".to_owned(),
    ];
    for table in [
        "crew_tasks",
        "crew_briefs",
        "crew_messages",
        "crew_leases",
        "crew_evidence",
        "crew_gates",
        "crew_results",
        "crew_eval_samples",
        "crew_lessons",
        "crew_lessons_forgotten",
        "crew_skill_proposals",
    ] {
        let rows: Vec<String> = {
            let conn = store.reader();
            let mut statement = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let width = statement.column_count();
            statement
                .query_map([], |row| {
                    (0..width)
                        .map(|i| Ok(format!("{:?}", row.get_ref(i)?)))
                        .collect::<rusqlite::Result<String>>()
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        for row in rows {
            for (number, secret) in secrets.iter().enumerate() {
                assert!(
                    !row.contains(secret.as_str()),
                    "{table} holds secret number {number}"
                );
            }
        }
    }
    let wire = serde_json::to_value(store.crew_brief(&id).unwrap().unwrap()).unwrap();
    assert!(wire.get("checks").is_none() && wire.get("protected_paths").is_none());
    assert!(columns(&store, "crew_answer_keys").contains(&"body".to_owned()));
}

#[test]
fn an_object_must_verify_and_belong_to_the_task() {
    let (_dir, store) = open();
    let id = task(&store);
    // An id that is not the object's hash.
    let CrewObject::Message(mut message) = object(example!("message.valid.question")) else {
        unreachable!()
    };
    message.body = orbyn_contracts::CrewLongText::new("A different body.").unwrap();
    let error = store
        .add_crew_object(&id, &CrewObject::Message(message))
        .unwrap_err();
    assert!(error.to_string().contains("not its hash"), "{error}");
    // A run that is not the task's.
    let other_run = object(example!("result.valid.stopped"));
    let error = store.add_crew_object(&id, &other_run).unwrap_err();
    assert!(error.to_string().contains("is not part of task"), "{error}");
    // A task that does not exist.
    let error = store
        .add_crew_object(
            "sha256:missing",
            &object(example!("message.valid.question")),
        )
        .unwrap_err();
    assert!(matches!(error, CoreError::NotFound(_)));
    // A type with no table in this slice, and a key that belongs to another brief.
    let claim = object(example!("claim.valid.unverified"));
    assert_eq!(
        refused_invalid(store.add_crew_object(&id, &claim).unwrap_err()),
        format!("a {} has no crew table yet", claim.type_name())
    );
    let mut wrong = key();
    wrong.brief = orbyn_contracts::CrewHash::new(format!("sha256:{}", "0".repeat(64))).unwrap();
    // The id must be recomputed after the edit, or the object is refused for not being its own hash
    // first and the brief rule is never reached.
    wrong.id = CrewObject::AnswerKey(wrong.clone()).computed_id().unwrap();
    assert_eq!(
        refused_invalid(
            store
                .create_crew_task(&brief(), &wrong, "run-02")
                .unwrap_err()
        ),
        "crew answer key refused: it belongs to another brief"
    );
    assert!(store.crew_messages(&id).unwrap().is_empty());
}

#[test]
fn stored_objects_cannot_be_rewritten() {
    let (_dir, store) = open();
    let id = task(&store);
    store
        .add_crew_object(&id, &object(example!("message.valid.question")))
        .unwrap();
    store
        .add_crew_object(&id, &object(example!("route-decision.valid.explicit")))
        .unwrap();
    let conn = store.writer();
    for table in ["crew_briefs", "crew_messages", "crew_route_decisions"] {
        let refused = conn
            .execute(&format!("UPDATE {table} SET body = '{{}}'"), [])
            .unwrap_err();
        assert!(
            refused.to_string().contains("immutable"),
            "{table}: {refused}"
        );
    }
    let refused = conn
        .execute("UPDATE crew_answer_keys SET body = '{}'", [])
        .unwrap_err();
    assert!(refused.to_string().contains("immutable"));
    // Only a task's state moves, and only to a state the lifecycle names.
    conn.execute(
        "UPDATE crew_tasks SET state = 'routed' WHERE id = ?1",
        [&id],
    )
    .unwrap();
    refused_by_table(
        conn.execute("UPDATE crew_tasks SET state = 'done' WHERE id = ?1", [&id]),
        "only a lifecycle state",
    );
    refused_by_table(
        conn.execute(
            "UPDATE crew_tasks SET stop_reason = 'tired' WHERE id = ?1",
            [&id],
        ),
        "only a stopped task names a reason",
    );
}

/// A route decision is kept with its task, only for the brief it answers (migration 31).
#[test]
fn a_route_decision_is_kept_with_its_task_and_only_for_its_brief() {
    let (_dir, store) = open();
    let id = task(&store);
    let decision = object(example!("route-decision.valid.explicit"));
    store.add_crew_object(&id, &decision).unwrap();
    store.add_crew_object(&id, &decision).unwrap();
    let kept = store.crew_route_decisions(&id).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].engine.as_str(), "codex");
    // A decision for another brief, or for another run, is not this task's.
    let CrewObject::RouteDecision(mut other) = decision.clone() else {
        unreachable!()
    };
    other.brief = orbyn_contracts::CrewHash::new(format!("sha256:{}", "1".repeat(64))).unwrap();
    other.id = CrewObject::RouteDecision(other.clone())
        .computed_id()
        .unwrap();
    let error = store
        .add_crew_object(&id, &CrewObject::RouteDecision(other))
        .unwrap_err();
    assert!(error.to_string().contains("is not part of task"), "{error}");
    let stray = object(example!("route-decision.valid.scored"));
    assert_eq!(
        refused_invalid(store.add_crew_object(&id, &stray).unwrap_err()),
        format!(
            "crew object {} is not part of task {id}",
            stray.id().as_str()
        )
    );
    assert_eq!(store.crew_route_decisions(&id).unwrap().len(), 1);
}

#[test]
fn deleting_a_task_removes_its_objects() {
    let (_dir, store) = open();
    let id = task(&store);
    store
        .add_crew_object(&id, &object(example!("lease.valid.granted")))
        .unwrap();
    store
        .add_crew_object(&id, &object(example!("route-decision.valid.explicit")))
        .unwrap();
    store
        .writer()
        .execute("DELETE FROM crew_tasks WHERE id = ?1", [&id])
        .unwrap();
    for table in [
        "crew_briefs",
        "crew_answer_keys",
        "crew_leases",
        "crew_route_decisions",
    ] {
        let left: i64 = store
            .reader()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "{table}");
    }
}

#[test]
fn a_database_without_crew_tables_gets_them_in_30_to_39() {
    let dir = TempDir::new();
    let path = dir.path().join("at29.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in super::migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version <= 29)
    {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO settings (key, value) VALUES ('kept', 'yes')",
        [],
    )
    .unwrap();
    let tables = |conn: &rusqlite::Connection| -> Vec<String> {
        conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'crew_%' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert!(tables(&conn).is_empty());
    drop(conn);

    let store = Store::open(&path, "a").unwrap();
    assert_eq!(
        store.upgrade(),
        Some(orbyn_contracts::DatabaseUpgrade {
            from: 29,
            to: super::migrations::MIGRATIONS.last().unwrap().0,
        })
    );
    assert_eq!(
        tables(&store.reader()),
        [
            "crew_acp_tier_revision",
            "crew_acp_tiers",
            "crew_added_lanes",
            "crew_always_on_observations",
            "crew_answer_keys",
            "crew_area_events",
            "crew_area_modes",
            "crew_artifact_prunes",
            "crew_autopilot_events",
            "crew_autopilot_modes",
            "crew_background",
            "crew_background_daily",
            "crew_background_events",
            "crew_background_runs",
            "crew_backtest_lanes",
            "crew_backtest_results",
            "crew_backtest_runs",
            "crew_bot_queue",
            "crew_briefs",
            "crew_bus_events",
            "crew_capacity_settings",
            "crew_decision_evidence",
            "crew_decision_scopes",
            "crew_decision_versions",
            "crew_decisions",
            "crew_deliveries",
            "crew_digest_claims",
            "crew_escape_check_tasks",
            "crew_escape_checks",
            "crew_escape_events",
            "crew_escape_retention_grants",
            "crew_escape_tombstones",
            "crew_escapes",
            "crew_eval_samples",
            "crew_evidence",
            "crew_facts",
            "crew_fallback_policies",
            "crew_feature_health",
            "crew_finding_dismissals",
            "crew_finding_repros",
            "crew_findings",
            "crew_fixes",
            "crew_forge_corrections",
            "crew_forge_merges",
            "crew_futures_experiments",
            "crew_futures_settings",
            "crew_gates",
            "crew_goal_candidates",
            "crew_goals",
            "crew_guard_targets",
            "crew_head_proofs",
            "crew_hunks",
            "crew_leases",
            "crew_lessons",
            "crew_lessons_forgotten",
            "crew_manual_checks",
            "crew_merge_queue",
            "crew_merge_work",
            "crew_merges",
            "crew_messages",
            "crew_needs_you_dismissed",
            "crew_needs_you_notified",
            "crew_oracle_runs",
            "crew_oracle_settings",
            "crew_paused_starts",
            "crew_person_commits",
            "crew_plan_steps",
            "crew_provenance_start",
            "crew_provider_holds",
            "crew_reality_candidates",
            "crew_reality_runs",
            "crew_reports",
            "crew_results",
            "crew_review_controls",
            "crew_review_publications",
            "crew_review_samples",
            "crew_reviews",
            "crew_role_grants",
            "crew_role_workspaces",
            "crew_route_decisions",
            "crew_routine_chains",
            "crew_routine_receipts",
            "crew_run_signatures",
            "crew_run_skill_ledger",
            "crew_runner_leases",
            "crew_runs",
            "crew_skill_proposals",
            "crew_solo_merges",
            "crew_task_checks",
            "crew_tasks",
            "crew_watch_changes",
            "crew_watch_state",
            "crew_worker_checkpoints"
        ]
    );
    let kept: String = store
        .reader()
        .query_row("SELECT value FROM settings WHERE key = 'kept'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(kept, "yes", "existing data survives the migration");
    // The tables work on the upgraded database, and the next start does nothing.
    let id = store
        .create_crew_task(&brief(), &key(), "run-01")
        .unwrap()
        .id;
    drop(store);
    let again = Store::open(&path, "b").unwrap();
    assert!(again.upgrade().is_none());
    assert!(again.crew_brief(&id).unwrap().is_some());
}

#[test]
fn migration_30_is_the_crew_migration_and_numbering_has_no_gap() {
    let versions: Vec<i64> = super::migrations::MIGRATIONS
        .iter()
        .map(|(v, _)| *v)
        .collect();
    assert!(versions.windows(2).all(|w| w[1] == w[0] + 1));
    assert!(versions.contains(&30) && versions.contains(&31) && versions.contains(&32));
    let sql = super::migrations::MIGRATIONS
        .iter()
        .find(|(v, _)| *v == 30)
        .unwrap()
        .1;
    assert!(sql.contains("CREATE TABLE crew_answer_keys"));
}

fn forge_intent(task_id: &str) -> ForgeMerge {
    ForgeMerge {
        task_id: task_id.into(),
        repo: "owned-fixture".into(),
        remote: "owned-bare-fixture".into(),
        branch: "main".into(),
        source: "crew/task".into(),
        candidate: "a".repeat(40),
        base: "b".repeat(40),
        combined: None,
        pull: None,
        phase: ForgePhase::Prepared,
        merge_commit: None,
        evidence: Vec::new(),
        note: None,
        merge_sent: false,
        pull_url: None,
        revision: 0,
    }
}

#[test]
fn forge_intent_keeps_identity_and_rejects_stale_or_backward_writers() {
    let (_dir, store) = open();
    let id = task(&store);
    let mut intent = forge_intent(&id);
    store.add_crew_forge_merge(&intent).unwrap();
    let mut stale = intent.clone();
    intent.combined = Some("c".repeat(40));
    intent.evidence = vec![format!("sha256:{}", "d".repeat(64))];
    intent.phase = ForgePhase::Publishing;
    store.save_crew_forge_merge(&mut intent).unwrap();
    refused_stale_row(
        store.save_crew_forge_merge(&mut stale).unwrap_err(),
        "a stale writer",
    );
    let mut wrong = intent.clone();
    wrong.candidate = "e".repeat(40);
    assert_eq!(
        refused_invalid(store.save_crew_forge_merge(&mut wrong).unwrap_err()),
        "a forge intent keeps its identity"
    );
    wrong = intent.clone();
    wrong.phase = ForgePhase::Prepared;
    assert_eq!(
        refused_invalid(store.save_crew_forge_merge(&mut wrong).unwrap_err()),
        "invalid forge intent transition"
    );
    assert_eq!(store.crew_forge_merge(&id).unwrap(), Some(intent));
    refused_by_constraint(
        store.add_crew_forge_merge(&forge_intent(&id)).unwrap_err(),
        "an intent is created once",
    );
}

#[test]
fn a_pull_request_address_is_kept_once_and_only_when_it_is_a_plain_web_address() {
    use super::usable_pull_url;
    assert_eq!(
        usable_pull_url(" https://example.invalid/repo/pull/7\n").as_deref(),
        Some("https://example.invalid/repo/pull/7")
    );
    for bad in [
        "",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://example.invalid/a b",
        "https://example.invalid/\u{7}",
        &format!("https://example.invalid/{}", "x".repeat(300)),
    ] {
        assert_eq!(usable_pull_url(bad), None, "{bad:?}");
    }
    let (_dir, store) = open();
    let id = task(&store);
    let mut intent = queued_forge(&store, &id, ForgePhase::AwaitingCi);
    assert_eq!(intent.pull_url, None);
    intent.pull_url = Some("https://example.invalid/repo/pull/7".into());
    store.save_crew_forge_merge(&mut intent).unwrap();
    assert_eq!(
        store.crew_forge_merge(&id).unwrap().unwrap().pull_url,
        intent.pull_url
    );
    let mut other = intent.clone();
    other.pull_url = Some("https://example.invalid/repo/pull/8".into());
    assert_eq!(
        refused_invalid(store.save_crew_forge_merge(&mut other).unwrap_err()),
        "a forge intent keeps its identity"
    );
}

fn queued_forge(store: &Store, id: &str, phase: ForgePhase) -> ForgeMerge {
    let mut entry = crate::crew::fixtures::merge_entry(id, "owned-fixture", "queued");
    entry.state = "blocked".into();
    store.add_merge_entry(&entry).unwrap();
    let mut intent = forge_intent(id);
    store.add_crew_forge_merge(&intent).unwrap();
    intent.combined = Some("c".repeat(40));
    intent.evidence = vec![format!("sha256:{}", "d".repeat(64))];
    for next in [ForgePhase::Publishing, ForgePhase::AwaitingCi] {
        intent.phase = next;
        intent.pull = (next == ForgePhase::AwaitingCi).then_some(7);
        store.save_crew_forge_merge(&mut intent).unwrap();
    }
    intent.phase = phase;
    store.save_crew_forge_merge(&mut intent).unwrap();
    intent
}

fn resolve_audits(store: &Store) -> usize {
    store
        .list_audit(None, 100)
        .unwrap()
        .iter()
        .filter(|row| row.action == "crew.merge.forge.resolve")
        .count()
}

#[test]
fn needs_person_has_no_way_out_for_the_pipeline_but_a_person_can_resolve_it() {
    let (_dir, store) = open();
    let id = task(&store);
    let intent = queued_forge(&store, &id, ForgePhase::NeedsPerson);
    // The ordinary writer can still never leave needs_person, whatever it asks for.
    for next in [
        ForgePhase::Prepared,
        ForgePhase::Publishing,
        ForgePhase::AwaitingCi,
        ForgePhase::MergeRequested,
        ForgePhase::Merged,
        ForgePhase::Rejected,
    ] {
        let mut attempt = intent.clone();
        attempt.phase = next;
        attempt.merge_commit = (next == ForgePhase::Merged).then(|| "e".repeat(40));
        assert_eq!(
            refused_invalid(store.save_crew_forge_merge(&mut attempt).unwrap_err()),
            "invalid forge intent transition",
            "{next:?}"
        );
    }
    // A person's answer is the only way out, and it needs the revision that was seen.
    assert!(matches!(
        store.resolve_crew_forge_merge(
            &id,
            intent.revision - 1,
            &ForgeResolution::Reject,
            "user",
            "test"
        ),
        Err(CoreError::Stale(_))
    ));
    assert_eq!(resolve_audits(&store), 0);
    let retried = store
        .resolve_crew_forge_merge(
            &id,
            intent.revision,
            &ForgeResolution::Retry,
            "user",
            "test",
        )
        .unwrap();
    assert_eq!(retried.phase, ForgePhase::AwaitingCi);
    assert_eq!(store.merge_entry(&id).unwrap().unwrap().state, "queued");
    assert_eq!(resolve_audits(&store), 1);
    // It is no longer waiting: the same answer is stale, and a pipeline state is not resolvable.
    assert!(matches!(
        store.resolve_crew_forge_merge(
            &id,
            retried.revision,
            &ForgeResolution::Reject,
            "user",
            "test"
        ),
        Err(CoreError::Stale(_))
    ));
    assert_eq!(resolve_audits(&store), 1);
}

#[test]
fn the_pipeline_can_set_merge_sent_but_never_clear_it() {
    let (_dir, store) = open();
    let id = task(&store);
    let mut intent = queued_forge(&store, &id, ForgePhase::MergeRequested);
    assert!(!intent.merge_sent);
    intent.merge_sent = true;
    store.save_crew_forge_merge(&mut intent).unwrap();
    let mut clearing = intent.clone();
    clearing.merge_sent = false;
    store.save_crew_forge_merge(&mut clearing).unwrap();
    assert!(clearing.merge_sent, "the saved intent keeps it");
    assert!(store.crew_forge_merge(&id).unwrap().unwrap().merge_sent);
    // Into needs_person and on: still set, and a reject keeps the intent in the rejected-pending set.
    clearing.phase = ForgePhase::NeedsPerson;
    store.save_crew_forge_merge(&mut clearing).unwrap();
    let rejected = store
        .resolve_crew_forge_merge(
            &id,
            clearing.revision,
            &ForgeResolution::Reject,
            "user",
            "test",
        )
        .unwrap();
    assert!(rejected.merge_sent);
    assert_eq!(store.crew_forge_rejected_pending().unwrap().len(), 1);
    assert!(
        store.crew_forge_unfinished().unwrap().is_empty(),
        "never starves the other recovery"
    );
    // Only a settle clears it, and only for a rejected intent.
    let settled = store
        .resolve_crew_forge_merge(
            &id,
            rejected.revision,
            &ForgeResolution::Settle,
            "core",
            "test",
        )
        .unwrap();
    assert!(!settled.merge_sent);
    assert!(store.crew_forge_rejected_pending().unwrap().is_empty());
}

#[test]
fn a_rejected_intent_is_final_and_a_failed_resolution_writes_nothing() {
    let (_dir, store) = open();
    let id = task(&store);
    let intent = queued_forge(&store, &id, ForgePhase::NeedsPerson);
    // A queue entry that already ended makes the whole answer fail: no audit row, the intent unchanged and still resolvable.
    store
        .set_merge_entry_state(
            &id,
            &crate::store::OPEN_MERGE_STATES,
            "rejected",
            Some("by someone"),
        )
        .unwrap()
        .expect_moved();
    assert_eq!(
        refused_invalid(
            store
                .resolve_crew_forge_merge(
                    &id,
                    intent.revision,
                    &ForgeResolution::Retry,
                    "user",
                    "test",
                )
                .unwrap_err()
        ),
        "this merge already ended"
    );
    assert_eq!(
        (
            resolve_audits(&store),
            store.crew_forge_merge(&id).unwrap().unwrap().phase
        ),
        (0, ForgePhase::NeedsPerson)
    );
    store
        .set_merge_entry_state(&id, &["rejected"], "blocked", None)
        .unwrap()
        .expect_moved();
    let rejected = store
        .resolve_crew_forge_merge(
            &id,
            intent.revision,
            &ForgeResolution::Reject,
            "user",
            "test",
        )
        .unwrap();
    assert_eq!(
        (
            rejected.phase,
            store.merge_entry(&id).unwrap().unwrap().state.as_str()
        ),
        (ForgePhase::Rejected, "rejected")
    );
    // Terminal for both writers, and it is not unfinished work for recovery.
    let mut again = rejected.clone();
    again.phase = ForgePhase::AwaitingCi;
    assert_eq!(
        refused_invalid(store.save_crew_forge_merge(&mut again).unwrap_err()),
        "invalid forge intent transition"
    );
    assert!(matches!(
        store.resolve_crew_forge_merge(
            &id,
            rejected.revision,
            &ForgeResolution::Retry,
            "user",
            "test"
        ),
        Err(CoreError::Stale(_))
    ));
    assert!(store.crew_forge_unfinished().unwrap().is_empty());
}

#[test]
fn a_retry_is_refused_when_publication_may_have_happened_and_a_merge_needs_its_pr() {
    let (_dir, store) = open();
    let id = task(&store);
    let mut intent = forge_intent(&id);
    let mut entry = crate::crew::fixtures::merge_entry(&id, "owned-fixture", "queued");
    entry.state = "blocked".into();
    store.add_merge_entry(&entry).unwrap();
    store.add_crew_forge_merge(&intent).unwrap();
    intent.combined = Some("c".repeat(40));
    intent.evidence = vec![format!("sha256:{}", "d".repeat(64))];
    intent.phase = ForgePhase::Publishing;
    store.save_crew_forge_merge(&mut intent).unwrap();
    intent.phase = ForgePhase::NeedsPerson;
    store.save_crew_forge_merge(&mut intent).unwrap();
    // Published without a PR number: running it again could publish twice, so only reject or the forge itself can end it.
    for resolution in [
        ForgeResolution::Retry,
        ForgeResolution::Merged {
            merge_commit: "e".repeat(40),
        },
    ] {
        assert!(matches!(
            store.resolve_crew_forge_merge(&id, intent.revision, &resolution, "user", "test"),
            Err(CoreError::Invalid(_))
        ));
    }
    assert_eq!(resolve_audits(&store), 0);
    assert!(
        store
            .resolve_crew_forge_merge(
                &id,
                intent.revision,
                &ForgeResolution::Reject,
                "user",
                "test"
            )
            .is_ok()
    );
}

#[test]
fn watch_claim_recovers_on_restart_but_completed_work_never_dispatches_twice() {
    let (dir, store) = open();
    let id = task(&store);
    assert!(
        store
            .claim_crew_merge_watch("watch:fixture:main:commit", &id)
            .unwrap()
    );
    assert!(
        !store
            .claim_crew_merge_watch("watch:fixture:main:commit", &id)
            .unwrap()
    );
    drop(store);
    let restarted = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-b").unwrap();
    assert!(
        restarted
            .claim_crew_merge_watch("watch:fixture:main:commit", &id)
            .unwrap()
    );
    restarted
        .finish_crew_merge_watch("watch:fixture:main:commit")
        .unwrap();
    drop(restarted);
    let restarted = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-c").unwrap();
    assert!(
        !restarted
            .claim_crew_merge_watch("watch:fixture:main:commit", &id)
            .unwrap()
    );
}

#[test]
fn creating_a_task_again_needs_the_same_key_and_run() {
    let (_dir, store) = open();
    let id = task(&store);
    // A corrected key (a different id) is refused, and the stored one stays.
    let mut corrected = key();
    corrected
        .protected_paths
        .push(orbyn_contracts::CrewPathPattern::new("extra/**").unwrap());
    corrected.id = CrewObject::AnswerKey(corrected.clone())
        .computed_id()
        .unwrap();
    let error = store
        .create_crew_task(&brief(), &corrected, "run-01")
        .unwrap_err();
    assert!(
        error.to_string().contains("different answer key"),
        "{error}"
    );
    assert_eq!(store.crew_answer_key(&id).unwrap(), Some(key()));
    // The same key under another run is refused too.
    let error = store
        .create_crew_task(&brief(), &key(), "run-02")
        .unwrap_err();
    assert!(error.to_string().contains("different run"), "{error}");
    assert_eq!(store.crew_task(&id).unwrap().unwrap().run_id, "run-01");
}

#[test]
fn a_worker_reads_the_brief_and_messages_but_nothing_with_the_checks() {
    let (_dir, store) = open();
    let id = task(&store);
    for text in [
        example!("message.valid.question"),
        example!("message.valid.blocker-to-lead"),
        example!("evidence.valid.test-pass"),
        example!("gate.valid.checks-by-code"),
        example!("result.valid.passed"),
    ] {
        store.add_crew_object(&id, &object(text)).unwrap();
    }
    let evidence = store.crew_evidence(&id).unwrap();
    assert!(
        evidence[0].command.as_str().contains("cargo test"),
        "the stored evidence names the command"
    );
    let shown = store.crew_worker_objects(&id, "worker-02").unwrap();
    let kinds: Vec<_> = shown
        .iter()
        .map(|o| CrewObject::from(o.clone()).type_name())
        .collect();
    assert_eq!(
        kinds,
        ["brief", "message"],
        "no evidence, gate, result or message to the lead"
    );
    let wire = serde_json::to_string(&shown).unwrap();
    for (label, secret) in [
        ("check command", evidence[0].command.as_str()),
        ("answer key id", key().id.as_str()),
        ("protected paths field", "protected_paths"),
        ("check id", "chk-tests"),
    ] {
        assert!(!wire.contains(secret), "a worker was shown the {label}");
    }
}

/// A message restated with another recipient, under its own content address.
fn message_to(to: &str, body: &str) -> CrewObject {
    let CrewObject::Message(mut message) = object(example!("message.valid.question")) else {
        unreachable!()
    };
    message.to = orbyn_contracts::CrewAddressee::new(to).unwrap();
    message.body = orbyn_contracts::CrewLongText::new(body).unwrap();
    message.wait_seconds = None;
    message.id = CrewObject::Message(message.clone()).computed_id().unwrap();
    CrewObject::Message(message)
}

#[test]
fn a_worker_sees_only_messages_to_all_or_to_itself() {
    let (_dir, store) = open();
    let id = task(&store);
    for (to, body) in [
        ("worker-01", "for A"),
        ("worker-02", "for B"),
        ("lead", "for the lead"),
        ("all", "for everyone"),
    ] {
        store.add_crew_object(&id, &message_to(to, body)).unwrap();
    }
    let bodies = |reader: &str| -> Vec<String> {
        store
            .crew_worker_objects(&id, reader)
            .unwrap()
            .into_iter()
            .filter_map(|o| match o {
                orbyn_contracts::WorkerObject::Message(m) => Some(m.body.to_string()),
                _ => None,
            })
            .collect()
    };
    // The example's author is worker-01, so its own broadcast is not shown back to it.
    assert_eq!(bodies("worker-01"), ["for A"]);
    assert_eq!(bodies("worker-02"), ["for B", "for everyone"]);
    assert_eq!(bodies("worker-03"), ["for everyone"]);
}

/// Migration 32: a task has a run row, and the task moves only along the lifecycle (H13).
#[test]
fn a_task_moves_only_along_the_lifecycle_and_a_pass_needs_evidence() {
    let (_dir, store) = open();
    let id = task(&store);
    store.add_crew_run(&id, "lead-thread", "worker-1").unwrap();
    let run = store.crew_run(&id).unwrap().unwrap();
    assert_eq!((run.attempts, run.worker_thread_id), (0, None));

    let state = |store: &Store| store.crew_task(&id).unwrap().unwrap().state;
    let refused =
        |to: &str, reason: Option<&str>| store.move_crew_task(&id, to, reason).unwrap_err();
    let transition_refused = |error: CoreError| {
        assert!(
            matches!(error, CoreError::InvalidTransition { .. }),
            "{error}"
        );
    };
    let reason_refused = |error: CoreError| {
        assert_eq!(
            refused_invalid(error),
            "a stopped task names its reason, and no other state has one"
        );
    };
    // `briefed` goes to `routed`, and not straight to `running`.
    transition_refused(refused("running", None));
    transition_refused(refused("verifying", None));
    assert_eq!(
        store.move_crew_task(&id, "routed", None).unwrap().state,
        "routed"
    );
    store
        .set_crew_worker(&id, "worker-thread", "/work", Some("abc"))
        .unwrap();
    assert_eq!(
        store.move_crew_task(&id, "running", None).unwrap().state,
        "running"
    );
    assert_eq!(
        store
            .crew_task_for_worker("worker-thread")
            .unwrap()
            .unwrap()
            .0
            .id,
        id
    );
    // Only `stopped` names a reason, and nothing passes without Evidence (H8).
    reason_refused(refused("stopped", None));
    reason_refused(refused("needs_person", Some("budget")));
    transition_refused(refused("passed", None));
    assert_eq!(state(&store), "running");

    // A report counts the attempt; a failure goes through `failed` to what the guard names.
    let attempt = |store: &Store, n: u32| {
        store
            .begin_crew_verification(&id, &format!("engine-run-{n}"), None)
            .unwrap();
        assert_eq!(state(store), "verifying");
    };
    attempt(&store, 1);
    let (moved, next) = store.fail_crew_verification(&id, "f1").unwrap();
    assert_eq!((moved.state.as_str(), next), ("running", Next::Retry));
    attempt(&store, 2);
    let (moved, next) = store.fail_crew_verification(&id, "f1").unwrap();
    assert_eq!(
        (moved.state.as_str(), next),
        ("changed_approach", Next::ChangeApproach)
    );
    // Only the core resumes the worker after a change of approach.
    assert!(matches!(
        store.begin_crew_verification(&id, "engine-run-x", None),
        Err(CoreError::InvalidTransition { .. })
    ));
    store.move_crew_task(&id, "running", None).unwrap();
    attempt(&store, 3);
    let (moved, next) = store.fail_crew_verification(&id, "f1").unwrap();
    assert_eq!((moved.state.as_str(), next), ("stopped", Next::Stop));
    let ended = store.crew_task(&id).unwrap().unwrap();
    assert_eq!(ended.stop_reason.as_deref(), Some("repeated_failure"));
    let run = store.crew_run(&id).unwrap().unwrap();
    assert_eq!(
        (run.failures, run.guard.streak, run.guard.approach_changed),
        (3, 3, true)
    );
    // A final task goes nowhere.
    for to in ["running", "passed", "cancelled", "needs_person"] {
        transition_refused(refused(to, None));
    }
    assert_eq!(
        refused_invalid(
            store
                .create_crew_task(&brief(), &key(), "run-02")
                .unwrap_err()
        ),
        format!("crew task {id} already exists with a different run"),
        "the same brief is one task with one run"
    );
}

/// KC8: a second death keeps `engine_error` for old readers and adds the typed detail; a person's re-run
/// answers the wait and clears the detail, while the reason every old reader sees stays.
#[test]
fn a_later_move_clears_the_stop_reason_and_its_detail() {
    let (_dir, store) = open();
    let id = task(&store);
    store.add_crew_run(&id, "lead-1", "worker-01").unwrap();
    for to in ["routed", "running"] {
        store.move_crew_task(&id, to, None).unwrap();
    }
    store
        .stop_crew_after_restart(&id, "already_resumed")
        .unwrap()
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE crew_tasks SET state = 'running' WHERE id = ?1",
            [&id],
        )
        .unwrap();

    let moved = store.move_crew_task(&id, "verifying", None).unwrap();
    assert_eq!(moved.state, "verifying");
    assert_eq!(
        (moved.stop_reason.as_deref(), moved.stop_detail.as_deref()),
        (None, None)
    );
}

/// H8: a pass names the Evidence this attempt made, and each id must be the task's.
#[test]
fn a_pass_needs_the_attempts_own_evidence() {
    let (_dir, store) = open();
    let id = task(&store);
    store.add_crew_run(&id, "lead-thread", "worker-1").unwrap();
    store.move_crew_task(&id, "routed", None).unwrap();
    store.move_crew_task(&id, "running", None).unwrap();
    store
        .begin_crew_verification(&id, "engine-run-1", None)
        .unwrap();
    let evidence = object(example!("evidence.valid.test-pass"));
    store.add_crew_object(&id, &evidence).unwrap();
    // Evidence from nowhere, or none, is not enough, and neither is any move to `passed`.
    for error in [
        store.pass_crew_task(&id, &[]).unwrap_err(),
        store
            .pass_crew_task(&id, &[format!("sha256:{}", "1".repeat(64))])
            .unwrap_err(),
        store.move_crew_task(&id, "passed", None).unwrap_err(),
    ] {
        assert_eq!(
            refused_invalid(error),
            "gate_needs_evidence: a task passes only with Evidence"
        );
    }
    assert_eq!(store.crew_task(&id).unwrap().unwrap().state, "verifying");
    let ids = [evidence.id().as_str().to_owned()];
    assert_eq!(store.pass_crew_task(&id, &ids).unwrap().state, "passed");
}

/// An explicit Solo turn survives a restart and is forgotten with its thread.
#[test]
fn a_crew_thread_mode_survives_a_restart_and_is_deleted_with_its_thread() {
    let dir = TempDir::new();
    let path = dir.path().join("orbyn.sqlite3");
    let store = Store::open(&path, "epoch-a").unwrap();
    let project = store
        .add_project(NewProject {
            path: dir.path().to_str().unwrap(),
            name: "Project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Solo thread".into(),
            engine: "alpha".into(),
            model: None,
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    assert_eq!(store.crew_thread_mode(&thread.id).unwrap(), None);
    store
        .set_crew_thread_mode(&thread.id, CrewThreadMode::Solo)
        .unwrap();
    drop(store);

    let store = Store::open(&path, "epoch-b").unwrap();
    assert_eq!(
        store.crew_thread_mode(&thread.id).unwrap(),
        Some(CrewThreadMode::Solo)
    );
    store.delete_thread(&thread.id, "test").unwrap();
    assert_eq!(store.crew_thread_mode(&thread.id).unwrap(), None);
}
