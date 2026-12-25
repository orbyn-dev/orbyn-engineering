//! Crew object storage, immutability, routing decisions, and schema migrations 30-39.

use orbyn_contracts::CrewObject;

use super::*;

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
    for (version, sql) in migrations::MIGRATIONS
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
            to: migrations::MIGRATIONS.last().unwrap().0,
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
            "crew_checkpoint_requests",
            "crew_counterexample_comparisons",
            "crew_counterexample_findings",
            "crew_counterexample_gate_receipts",
            "crew_counterexample_reality_bindings",
            "crew_counterexample_runs",
            "crew_counterexample_scenarios",
            "crew_decision_evidence",
            "crew_decision_scopes",
            "crew_decision_task_seen",
            "crew_decision_versions",
            "crew_decisions",
            "crew_deliverables",
            "crew_deliveries",
            "crew_digest_claims",
            "crew_direct_messages",
            "crew_dispatch_intents",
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
            "crew_feature_repair_proposals",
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
            "crew_worker_checkpoints",
            "crew_workflows"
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
    let versions: Vec<i64> = migrations::MIGRATIONS.iter().map(|(v, _)| *v).collect();
    // The reconciled ledger ends with plugins/voice/computer Phase 0 at 141, E2's all-channel stall
    // checkpoint extension at 142, the Slice C dispatch-intent index at 143, the store hardening
    // indexes/cascade migrations at 144–147, channel crew runs at 148, the Claude path
    // preference cleanup at 149 and per-task decision delivery dedup at 153, after the usage/selection
    // stack at 134–140 (139 direct-message attachment snapshot, 140 reusable workflows), main's
    // Next-Gen (128–131) and Counterexamples (132–133); 133 depends on Reality at 130.
    assert_eq!(
        versions.last(),
        migrations::MIGRATIONS.last().map(|(version, _)| version)
    );
    assert!(versions.contains(&143));
    assert!(versions.contains(&148));
    assert!(versions.contains(&149));
    assert!(versions.contains(&153));
    assert!(versions.windows(2).all(|w| w[1] == w[0] + 1));
    assert!(versions.contains(&30) && versions.contains(&31) && versions.contains(&32));
    let sql = migrations::MIGRATIONS
        .iter()
        .find(|(v, _)| *v == 30)
        .unwrap()
        .1;
    assert!(sql.contains("CREATE TABLE crew_answer_keys"));
}

#[test]
fn flow_batch_keeps_verified_objects_and_latest_delivery_per_recipient() {
    let (_dir, store) = open();
    let id = task(&store);
    store.add_crew_run(&id, "lead", "member").unwrap();
    for text in [
        example!("message.valid.question"),
        example!("route-decision.valid.explicit"),
        example!("evidence.valid.test-pass"),
        example!("gate.valid.checks-by-code"),
        example!("result.valid.passed"),
    ] {
        store.add_crew_object(&id, &object(text)).unwrap();
    }
    let batch = store
        .crew_flow_batch([id.as_str(), id.as_str()], crate::CrewRead::List)
        .unwrap();
    let data = batch.get(&id).unwrap();
    assert_eq!(data.task, store.crew_task(&id).unwrap());
    assert_eq!(data.run, store.crew_run(&id).unwrap());
    assert_eq!(data.brief, store.crew_brief(&id).unwrap());
    assert_eq!(data.routes, store.crew_route_decisions(&id).unwrap());
    assert_eq!(data.evidence, store.crew_evidence(&id).unwrap());
    assert_eq!(data.gates, store.crew_gates(&id).unwrap());
    assert_eq!(data.results, store.crew_results(&id).unwrap());

    let message = store.crew_messages(&id).unwrap().pop().unwrap();
    let delivery = |recipient, mode| {
        store
            .record_crew_delivery(message.id.as_str(), recipient, "thread", mode, None)
            .unwrap()
    };
    let check = |mode: Option<&str>, recipients| {
        let (edges, cut) = store.crew_message_edges("crew-01", 10, 100).unwrap();
        assert!(!cut);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].mode.as_deref(), mode);
        assert_eq!(edges[0].recipients, recipients);
        let (labels, total) = store.crew_message_labels("crew-01", None, 10, 0).unwrap();
        assert_eq!(total, 1);
        assert_eq!(labels[0].mode.as_deref(), mode);
        assert_eq!(labels[0].recipients, recipients);
        assert_eq!(labels[0].delivered_at.is_some(), mode.is_some());
    };
    check(None, 0);
    delivery("a", "held");
    delivery("b", "live");
    check(None, 2);
    delivery("a", "live");
    check(Some("live"), 2);
}
