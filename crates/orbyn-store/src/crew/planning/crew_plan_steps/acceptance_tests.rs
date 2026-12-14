#[test]
fn crew_step_acceptance_requires_the_started_claim_and_exact_scope() {
    let (f, worker, run, _) = assigned();
    let store = &f.store;
    let project = store.thread(&worker).unwrap().project_id;
    let read = || store.session_plan_assignments(&f.thread).unwrap().remove(0);
    let accept = || store.accept_crew_plan_step(TASK, &worker, &run, &project);
    assert!(accept().is_err());
    store.claim_crew_plan_step(TASK, &worker, &run).unwrap();
    assert!(accept().is_err());
    assert!(read().accepted_at.is_none());
    store.mark_running(&run).unwrap();
    for (task, owner, attempt, scope) in [
        ("wrong", worker.as_str(), run.as_str(), project.as_str()),
        (TASK, f.thread.as_str(), &run, &project),
        (TASK, &worker, "other-run", &project),
        (TASK, &worker, &run, "other-project"),
    ] {
        assert!(
            store
                .accept_crew_plan_step(task, owner, attempt, scope)
                .is_err()
        );
    }
    let before = read();
    assert!(before.started_at.is_some() && before.accepted_at.is_none());
    let plan = store.session_plan(&f.thread).unwrap();
    let task = store.crew_task(TASK).unwrap();
    let accepted = accept().unwrap();
    assert!(!accepted.is_empty());
    assert_eq!(
        read(),
        SessionPlanAssignment {
            accepted_at: Some(accepted.clone()),
            ..before
        }
    );
    assert_eq!(accept().unwrap(), accepted);
    let receipts: i64 = store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM audit_events WHERE action='crew.plan_step.accepted'
         AND target=?1 AND thread_id=?2 AND run_id=?3 AND actor='worker'
         AND source='crew_accept_step' AND decision IS NULL",
            params![TASK, worker, run],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(receipts, 1);
    assert_eq!(store.session_plan(&f.thread).unwrap(), plan);
    assert_eq!(store.crew_task(TASK).unwrap(), task);
    assert!(store.claim_crew_plan_step(TASK, &worker, &run).is_err());
    assert!(store.require_unclaimed_crew_run(&run).is_err());
    assert!(store.list_queue(&worker).unwrap().is_empty());
    drop(f.store);
    let reopened = Store::open(&f.path, "epoch-b").unwrap();
    assert_eq!(
        reopened.session_plan_assignments(&f.thread).unwrap()[0]
            .accepted_at
            .as_deref(),
        Some(accepted.as_str())
    );
}

#[test]
fn crew_step_acceptance_rechecks_authority_even_when_replaying_a_receipt() {
    for change in [
        "revision",
        "detach",
        "trust",
        "cancel",
        "ended_task",
        "ended_run",
        "epoch",
    ] {
        for accepted in [false, true] {
            let (f, worker, run, _) = assigned();
            let store = &f.store;
            let project = store.thread(&worker).unwrap().project_id;
            store.claim_crew_plan_step(TASK, &worker, &run).unwrap();
            store.mark_running(&run).unwrap();
            let accept = || store.accept_crew_plan_step(TASK, &worker, &run, &project);
            let prior = accepted.then(|| accept().unwrap());
            match change {
                "revision" | "detach" => {
                    let plan = (change == "revision")
                        .then(|| store.session_plan(&f.thread).unwrap().plan.unwrap());
                    store
                        .update_session_plan(
                            &f.thread,
                            &UpdateSessionPlan {
                                expected_revision: 1,
                                plan,
                            },
                        )
                        .unwrap();
                }
                "trust" => {
                    store
                        .writer()
                        .execute("UPDATE projects SET trusted=0 WHERE id=?1", [&project])
                        .unwrap();
                }
                "cancel" => {
                    store.begin_crew_cancel(TASK, "user", None).unwrap();
                }
                "ended_task" => {
                    store.move_crew_task(TASK, "needs_person", None).unwrap();
                    store.move_crew_task(TASK, "cancelled", None).unwrap();
                }
                "ended_run" => {
                    store
                        .finish_run(&run, orbyn_contracts::RunState::Completed, None)
                        .unwrap();
                }
                "epoch" => {
                    store
                        .writer()
                        .execute(
                            "UPDATE runs SET owner_epoch='another-process' WHERE id=?1",
                            [&run],
                        )
                        .unwrap();
                }
                _ => unreachable!(),
            }
            assert!(accept().is_err(), "{change}, accepted={accepted}");
            if change == "trust" {
                store.trust_project(&project, "tester").unwrap();
            }
            let stored = store.session_plan_assignments(&f.thread).unwrap().remove(0);
            assert_eq!(stored.accepted_at, prior, "{change}");
        }
    }
}

#[test]
fn crew_step_acceptance_legacy_start_survives_reopen_without_an_inferred_receipt() {
    let (f, worker, run, _) = assigned();
    f.store.claim_crew_plan_step(TASK, &worker, &run).unwrap();
    f.store.mark_running(&run).unwrap();
    let prior = f
        .store
        .session_plan_assignments(&f.thread)
        .unwrap()
        .remove(0);
    assert!(prior.started_at.is_some() && prior.accepted_at.is_none());
    drop(f.store);
    let reopened = Store::open(&f.path, "epoch-b").unwrap();
    let row = reopened
        .session_plan_assignments(&f.thread)
        .unwrap()
        .remove(0);
    assert_eq!(row.started_at, prior.started_at);
    assert_eq!(row.claimed_at, prior.claimed_at);
    assert!(row.accepted_at.is_none());
}

#[test]
fn crew_step_acceptance_ignores_unrelated_audit_events() {
    let (f, worker, run, _) = assigned();
    let store = &f.store;
    store.claim_crew_plan_step(TASK, &worker, &run).unwrap();
    store.mark_running(&run).unwrap();
    for field in ["actor", "source", "action", "task", "worker", "run"] {
        let value = |name, expected: &str| {
            if field == name {
                "other".to_owned()
            } else {
                expected.to_owned()
            }
        };
        let record = AuditRecord {
            actor: value("actor", "worker"),
            source: value("source", "crew_accept_step"),
            action: value("action", "crew.plan_step.accepted"),
            target: value("task", TASK),
            thread_id: Some(value("worker", &worker)),
            run_id: Some(value("run", &run)),
            decision: None,
            detail: json!({}),
        };
        store.commit(|tx, _| insert_audit(tx, &record)).unwrap();
    }
    let read = || store.session_plan_assignments(&f.thread).unwrap().remove(0);
    assert!(read().accepted_at.is_none());
    let project = store.thread(&worker).unwrap().project_id;
    let accepted = store
        .accept_crew_plan_step(TASK, &worker, &run, &project)
        .unwrap();
    assert_eq!(read().accepted_at, Some(accepted));
}

#[test]
fn crew_step_acceptance_discovery_survives_both_startup_orders_without_an_early_write() {
    for engine_first in [false, true] {
        let (f, worker, run, _) = assigned();
        let store = &f.store;
        let project = store.thread(&worker).unwrap().project_id;
        store
            .writer()
            .execute("UPDATE crew_tasks SET state='routed' WHERE id=?1", [TASK])
            .unwrap();
        let offered = || {
            store
                .offers_crew_step_acceptance(&worker, &run, &project)
                .unwrap()
        };
        let accept = || store.accept_crew_plan_step(TASK, &worker, &run, &project);
        let read = || store.session_plan_assignments(&f.thread).unwrap().remove(0);
        assert!(!offered());
        store.claim_crew_plan_step(TASK, &worker, &run).unwrap();
        assert!(offered());
        assert!(accept().is_err());
        assert!(read().accepted_at.is_none());
        if engine_first {
            store.mark_running(&run).unwrap();
        } else {
            store.move_crew_task(TASK, "running", None).unwrap();
        }
        assert!(offered());
        assert_eq!(read().started_at.is_some(), engine_first);
        assert!(accept().is_err());
        assert!(read().accepted_at.is_none());
        if engine_first {
            store.move_crew_task(TASK, "running", None).unwrap();
        } else {
            store.mark_running(&run).unwrap();
        }
        let receipt = accept().unwrap();
        assert_eq!(read().accepted_at, Some(receipt));
    }
}
