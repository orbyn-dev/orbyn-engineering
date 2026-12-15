//! Gate history tests for passed, blocked, overridden, and deduplicated error gates.

use orbyn_contracts::{
    AnswerKey, Brief, BriefBudget, BriefEffect, BriefKind, CheckKind, CheckOutcome, CrewAuthor,
    CrewCheck, CrewCommit, CrewHash, CrewId, CrewMember, CrewObject, CrewRole, CrewShortText,
    CrewTimestamp, CrewToken, Evidence, Gate, GateDecider, GateDecision, GateHistoryOutcome,
    GateStage, Worktree,
};
use rusqlite::params;
use serde_json::json;

use crate::Store;
use crate::testing::TempDir;
use crate::util::format_unix;
use crate::{NewProject, NewThread};

pub(super) fn open() -> (TempDir, Store) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
    (dir, store)
}

pub(super) fn zero_hash(tag: u8) -> CrewHash {
    CrewHash::new(format!("sha256:{}", format!("{tag:02x}").repeat(32))).unwrap()
}

pub(super) fn ts(unix: i64) -> CrewTimestamp {
    CrewTimestamp::new(format_unix(unix)).unwrap()
}

pub(super) fn make_task(
    store: &Store,
    seed: u8,
    outcome: &str,
    created_unix: i64,
    run_id: &str,
) -> String {
    let crew_id = CrewId::new("crew-01").unwrap();
    let mut brief = Brief {
        v: 0,
        id: zero_hash(seed),
        crew_id: crew_id.clone(),
        author: CrewAuthor {
            role: CrewRole::Lead,
            engine: CrewToken::new("claude").unwrap(),
            member: Some(CrewMember::new("lead-a").unwrap()),
        },
        created_at: ts(created_unix),
        kind: BriefKind::Implement,
        outcome: outcome.to_owned(),
        inputs: vec![],
        files: vec![],
        allowed_effects: vec![BriefEffect::ReadRepo, BriefEffect::RunChecks],
        stop_when: vec![CrewShortText::new("Tests pass").unwrap()],
        budget: BriefBudget {
            turns: 10,
            minutes: 30,
        },
        needs: None,
        engine: None,
        refs: None,
    };
    brief.id = CrewObject::Brief(brief.clone()).computed_id().unwrap();

    let mut key = AnswerKey {
        v: 0,
        id: zero_hash(seed.wrapping_add(1)),
        crew_id,
        author: CrewAuthor {
            role: CrewRole::Lead,
            engine: CrewToken::new("claude").unwrap(),
            member: Some(CrewMember::new("lead-a").unwrap()),
        },
        created_at: ts(created_unix),
        brief: brief.id.clone(),
        checks: vec![CrewCheck {
            id: CrewId::new("chk-tests").unwrap(),
            kind: CheckKind::Command,
            params: json!({ "run": "cargo test" }),
            proves: CrewShortText::new("Unit tests pass").unwrap(),
            does_not_prove: None,
        }],
        protected_paths: vec![],
    };
    key.id = CrewObject::AnswerKey(key.clone()).computed_id().unwrap();

    let task = store.create_crew_task(&brief, &key, run_id).unwrap();
    let stamp = format_unix(created_unix);
    store
        .writer()
        .execute(
            "UPDATE crew_tasks SET created_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![task.id, stamp],
        )
        .unwrap();
    task.id
}

pub(super) fn make_evidence(
    run_id: &str,
    created_unix: i64,
    outcome: CheckOutcome,
    exit_code: Option<u32>,
    excerpt: &str,
) -> Evidence {
    let mut ev = Evidence {
        v: 0,
        id: zero_hash(99),
        crew_id: CrewId::new("crew-01").unwrap(),
        author: CrewAuthor {
            role: CrewRole::Core,
            engine: CrewToken::new("orbyn").unwrap(),
            member: None,
        },
        created_at: ts(created_unix),
        run_id: CrewId::new(run_id).unwrap(),
        check: CrewId::new("chk-tests").unwrap(),
        claim: None,
        command: CrewShortText::new("cargo test").unwrap(),
        outcome,
        exit_code,
        duration_ms: 1200,
        commit: CrewCommit::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
        log_hash: zero_hash(88),
        excerpt: excerpt.to_owned(),
        artifacts: vec![],
        proves: CrewShortText::new("Unit tests pass").unwrap(),
        does_not_prove: CrewShortText::new("Nothing else").unwrap(),
        page: None,
    };
    ev.id = CrewObject::Evidence(ev.clone()).computed_id().unwrap();
    ev
}

pub(super) fn make_gate(
    task_id: &str,
    run_id: &str,
    created_unix: i64,
    stage: GateStage,
    decision: GateDecision,
    decided_by: GateDecider,
    evidence: Vec<CrewHash>,
) -> Gate {
    let role = if decided_by == GateDecider::Person {
        CrewRole::Person
    } else {
        CrewRole::Core
    };
    let mut gate = Gate {
        v: 0,
        id: zero_hash(77),
        crew_id: CrewId::new("crew-01").unwrap(),
        author: CrewAuthor {
            role,
            engine: CrewToken::new("orbyn").unwrap(),
            member: None,
        },
        created_at: ts(created_unix),
        run_id: CrewId::new(run_id).unwrap(),
        stage,
        subject: CrewHash::new(task_id).unwrap(),
        decision,
        decided_by,
        evidence,
        reason: CrewShortText::new("Gate decided").unwrap(),
        lane: None,
    };
    gate.id = CrewObject::Gate(gate.clone()).computed_id().unwrap();
    gate
}

#[test]
fn empty_store_returns_zero_counts_and_no_entries() {
    let (_dir, store) = open();
    let summary = store.gate_history(1_700_000_000, 100).unwrap();
    assert_eq!(summary.period_label, "Last 7 days");
    assert_eq!(summary.counts.reviews, 0);
    assert_eq!(summary.counts.passed, 0);
    assert_eq!(summary.counts.blocked, 0);
    assert_eq!(summary.counts.overridden, 0);
    assert!(summary.entries.is_empty());
    assert!(summary.error_notice.is_none());
}

#[test]
fn maps_passed_blocked_overridden_gates_and_excludes_finding_check() {
    let (_dir, store) = open();
    let now_unix = 1_800_000_000;

    let project = store
        .add_project(NewProject {
            path: "/tmp/repo-gate-history",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let lead = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Lead thread".into(),
            engine: "claude".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let worker = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Worker thread".into(),
            engine: "claude".into(),
            model: None,
            cwd: "/tmp/wt-redirect".into(),
            worktree: Some(Worktree {
                path: "/tmp/wt-redirect".into(),
                branch: "fix/redirect-allowlist".into(),
                base: "main".into(),
            }),
            skill_profile: None,
            parent_thread_id: Some(lead.id.clone()),
            relation: None,
            scratch: false,
        })
        .unwrap();

    // 1. Blocked gate (newest: now - 600s) with evidence exit code 1 + excerpt.
    let t_blocked = make_task(
        &store,
        1,
        "Fix redirect host check",
        now_unix - 600,
        "run-1",
    );
    store
        .add_crew_run(&t_blocked, &lead.id, "worker-a")
        .unwrap();
    store
        .set_crew_worker(&t_blocked, &worker.id, "/tmp/wt-redirect", None)
        .unwrap();
    let ev_fail = make_evidence(
        "run-1",
        now_unix - 600,
        CheckOutcome::Fail,
        Some(1),
        "FAIL auth/redirect.test.ts",
    );
    store
        .add_crew_object(&t_blocked, &CrewObject::Evidence(ev_fail.clone()))
        .unwrap();
    let g_blocked = make_gate(
        &t_blocked,
        "run-1",
        now_unix - 600,
        GateStage::Checks,
        GateDecision::Fail,
        GateDecider::Code,
        vec![ev_fail.id.clone()],
    );
    store
        .add_crew_object(&t_blocked, &CrewObject::Gate(g_blocked.clone()))
        .unwrap();

    // Per-finding confirmation gate on the same task must be excluded so it doesn't inflate review counts.
    let g_finding = make_gate(
        &t_blocked,
        "run-1",
        now_unix - 500,
        GateStage::FindingCheck,
        GateDecision::Confirmed,
        GateDecider::ConfirmedFinding,
        vec![ev_fail.id.clone()],
    );
    store
        .add_crew_object(&t_blocked, &CrewObject::Gate(g_finding))
        .unwrap();

    // 2. Passed gate (now - 3600s) with exit code 0 hidden from red badge, excerpt kept.
    let t_passed = make_task(
        &store,
        2,
        "Tighten token redaction",
        now_unix - 3600,
        "run-2",
    );
    let ev_pass = make_evidence(
        "run-2",
        now_unix - 3600,
        CheckOutcome::Pass,
        Some(0),
        "PASS auth/session.test.ts",
    );
    store
        .add_crew_object(&t_passed, &CrewObject::Evidence(ev_pass.clone()))
        .unwrap();
    let g_passed = make_gate(
        &t_passed,
        "run-2",
        now_unix - 3600,
        GateStage::Checks,
        GateDecision::Pass,
        GateDecider::Code,
        vec![ev_pass.id.clone()],
    );
    store
        .add_crew_object(&t_passed, &CrewObject::Gate(g_passed.clone()))
        .unwrap();

    // 3. Overridden gate (now - 7200s): Person Pass without evidence.
    let t_overridden = make_task(
        &store,
        3,
        "Update retry backoff docs",
        now_unix - 7200,
        "run-3",
    );
    let g_overridden = make_gate(
        &t_overridden,
        "run-3",
        now_unix - 7200,
        GateStage::Checks,
        GateDecision::Pass,
        GateDecider::Person,
        vec![],
    );
    store
        .add_crew_object(&t_overridden, &CrewObject::Gate(g_overridden.clone()))
        .unwrap();

    // 4. Stale gate (> 7 days old): must be excluded.
    let t_old = make_task(&store, 4, "Old gate", now_unix - 8 * 86_400, "run-4");
    let ev_old = make_evidence(
        "run-4",
        now_unix - 8 * 86_400,
        CheckOutcome::Pass,
        Some(0),
        "ok",
    );
    store
        .add_crew_object(&t_old, &CrewObject::Evidence(ev_old.clone()))
        .unwrap();
    let g_old = make_gate(
        &t_old,
        "run-4",
        now_unix - 8 * 86_400,
        GateStage::Checks,
        GateDecision::Pass,
        GateDecider::Code,
        vec![ev_old.id],
    );
    store
        .add_crew_object(&t_old, &CrewObject::Gate(g_old))
        .unwrap();

    let summary = store.gate_history(now_unix, 100).unwrap();
    assert_eq!(summary.period_label, "Last 7 days");
    assert_eq!(summary.counts.reviews, 3);
    assert_eq!(summary.counts.passed, 1);
    assert_eq!(summary.counts.blocked, 1);
    assert_eq!(summary.counts.overridden, 1);
    assert!(summary.error_notice.is_none());
    assert_eq!(summary.entries.len(), 3);

    let first = &summary.entries[0];
    assert_eq!(first.id, g_blocked.id.as_str());
    assert_eq!(first.title, "Fix redirect host check");
    assert_eq!(first.branch, "fix/redirect-allowlist");
    assert_eq!(first.outcome, GateHistoryOutcome::Blocked);
    assert_eq!(first.exit_code, Some(1));
    assert_eq!(first.log.as_deref(), Some("FAIL auth/redirect.test.ts"));
    assert_eq!(first.thread_id.as_deref(), Some(worker.id.as_str()));

    let second = &summary.entries[1];
    assert_eq!(second.id, g_passed.id.as_str());
    assert_eq!(second.outcome, GateHistoryOutcome::Passed);
    assert_eq!(second.exit_code, None);
    assert_eq!(second.log.as_deref(), Some("PASS auth/session.test.ts"));

    let third = &summary.entries[2];
    assert_eq!(third.id, g_overridden.id.as_str());
    assert_eq!(third.outcome, GateHistoryOutcome::Overridden);
    assert_eq!(third.exit_code, None);
    assert_eq!(third.log, None);

    let records = store.gate_history_records(now_unix, 100).unwrap();
    assert_eq!(records.items[0].crew_id, "crew-01");
    assert_eq!(records.items[0].entry.id, g_blocked.id.as_str());
}

#[test]
fn deduplicates_check_error_gates_and_populates_error_notice() {
    let (_dir, store) = open();
    let now_unix = 1_800_000_000;

    // 1. Task stopped with engine_error and NO gates -> single Error row.
    let t_engine = make_task(
        &store,
        10,
        "Verify provider guard",
        now_unix - 300,
        "run-err-1",
    );
    store.move_crew_task(&t_engine, "routed", None).unwrap();
    store.move_crew_task(&t_engine, "running", None).unwrap();
    store
        .move_crew_task(&t_engine, "stopped", Some("engine_error"))
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE crew_tasks SET updated_at = ?2 WHERE id = ?1",
            params![t_engine, format_unix(now_unix - 300)],
        )
        .unwrap();

    // 2. Task with errored evidence and a Fail gate citing only that error evidence -> single Error row (NOT Blocked + Error).
    let t_gate_err = make_task(&store, 11, "Run check runner", now_unix - 120, "run-err-2");
    let ev_err = make_evidence(
        "run-err-2",
        now_unix - 120,
        CheckOutcome::Error,
        Some(2),
        "ERR reviewer model signed out",
    );
    store
        .add_crew_object(&t_gate_err, &CrewObject::Evidence(ev_err.clone()))
        .unwrap();
    let g_err = make_gate(
        &t_gate_err,
        "run-err-2",
        now_unix - 120,
        GateStage::Checks,
        GateDecision::Fail,
        GateDecider::Code,
        vec![ev_err.id],
    );
    store
        .add_crew_object(&t_gate_err, &CrewObject::Gate(g_err.clone()))
        .unwrap();

    // 3. Task with errored evidence that later got a passing gate: no error row, 1 Passed row.
    let t_recovered = make_task(&store, 12, "Recovered task", now_unix - 60, "run-ok");
    let ev_old_err = make_evidence(
        "run-ok",
        now_unix - 90,
        CheckOutcome::Error,
        Some(2),
        "transient error",
    );
    let ev_pass = make_evidence("run-ok", now_unix - 60, CheckOutcome::Pass, Some(0), "ok");
    store
        .add_crew_object(&t_recovered, &CrewObject::Evidence(ev_old_err))
        .unwrap();
    store
        .add_crew_object(&t_recovered, &CrewObject::Evidence(ev_pass.clone()))
        .unwrap();
    let g_pass = make_gate(
        &t_recovered,
        "run-ok",
        now_unix - 60,
        GateStage::Checks,
        GateDecision::Pass,
        GateDecider::Code,
        vec![ev_pass.id],
    );
    store
        .add_crew_object(&t_recovered, &CrewObject::Gate(g_pass))
        .unwrap();

    let summary = store.gate_history(now_unix, 100).unwrap();
    assert_eq!(summary.counts.reviews, 1);
    assert_eq!(summary.counts.passed, 1);
    assert_eq!(summary.counts.blocked, 0);
    assert_eq!(summary.entries.len(), 3);
    assert_eq!(summary.entries[0].outcome, GateHistoryOutcome::Passed);
    assert_eq!(summary.entries[1].id, g_err.id.as_str());
    assert_eq!(summary.entries[1].outcome, GateHistoryOutcome::Error);
    assert_eq!(summary.entries[1].exit_code, Some(2));
    assert_eq!(
        summary.entries[1].log.as_deref(),
        Some("ERR reviewer model signed out")
    );
    assert_eq!(summary.entries[2].id, format!("error:{t_engine}"));
    assert_eq!(summary.entries[2].outcome, GateHistoryOutcome::Error);
    assert_eq!(summary.entries[2].title, "Verify provider guard");

    let notice = summary.error_notice.expect("error notice populated");
    assert!(notice.can_open_providers);
    assert!(notice.message.contains("2 reviews couldn’t run"));

    // Truncating entries to limit=1 keeps full-window counts and error_notice accurate.
    let limited = store.gate_history(now_unix, 1).unwrap();
    assert_eq!(limited.entries.len(), 1);
    assert_eq!(limited.counts.reviews, 1);
    assert!(limited.error_notice.is_some());
}

#[test]
fn skips_unparseable_timestamps_even_when_now_is_under_window() {
    let (_dir, store) = open();
    let t_bad = make_task(&store, 20, "Corrupt timestamp", 100, "run-bad");
    store.move_crew_task(&t_bad, "routed", None).unwrap();
    store.move_crew_task(&t_bad, "running", None).unwrap();
    store
        .move_crew_task(&t_bad, "stopped", Some("engine_error"))
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE crew_tasks SET created_at = 'not-a-date', updated_at = 'not-a-date' WHERE id = ?1",
            params![t_bad],
        )
        .unwrap();

    let summary = store.gate_history(500, 100).unwrap();
    assert!(summary.entries.is_empty());
    assert!(summary.error_notice.is_none());
}
