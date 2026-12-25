//! Deterministic EXPLAIN QUERY PLAN budgets and seeded scaling baseline harness.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use orbyn_contracts::AgUiEvent;
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde_json::{Value, json};

use super::{delta, fixture};
use crate::runs::usage_query::effective_page_sql;
use crate::testing::TempDir;
use crate::threads::search::{SearchCursor, SearchScope};
use crate::{ACTIVE_STATES, Store};

fn explain(store: &Store, sql: &str, args: Vec<SqlValue>) -> String {
    let conn = store.reader();
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let rows = stmt
        .query_map(params_from_iter(args), |r| r.get::<_, String>(3))
        .unwrap();
    rows.map(std::result::Result::unwrap)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Runs `EXPLAIN QUERY PLAN` on the hot target queries and Migration 147's cumulative query.
pub(super) fn hot_query_plans(store: &Store) -> Vec<(&'static str, String)> {
    let (s, i) = (|v: &str| SqlValue::Text(v.to_owned()), SqlValue::Integer);
    let sel = crate::threads::core::hydrated_select("FROM threads t");
    let ord = "ORDER BY (t.pinned_at IS NULL), t.position, t.created_at DESC";
    let q = [
        ("list_threads_live_all", format!("{sel} WHERE t.archived_at IS NULL {ord}"), vec![]),
        ("list_threads_live_by_project", format!("{sel} WHERE t.project_id = ?1 AND t.archived_at IS NULL {ord}"), vec![s("p1")]),
        ("list_threads_archived_all", format!("{sel} WHERE t.archived_at IS NOT NULL {ord}"), vec![]),
        ("list_threads_archived_by_project", format!("{sel} WHERE t.project_id = ?1 AND t.archived_at IS NOT NULL {ord}"), vec![s("p1")]),
        ("list_active_run_threads", format!("{} WHERE ar.state IN {ACTIVE_STATES} AND t.archived_at IS NULL", crate::threads::core::hydrated_select("FROM runs ar JOIN threads t ON t.id = ar.thread_id")), vec![]),
        ("unread_threads", "SELECT COUNT(*) FROM threads WHERE unread = 1 AND archived_at IS NULL".into(), vec![]),
        ("with_run_state_latest", "SELECT id, thread_id, state, error, started_at, ended_at, chief_comms_mode, chief_silent_handoff FROM runs WHERE thread_id = ?1 ORDER BY started_at DESC, id DESC LIMIT 1".into(), vec![s("t1")]),
        ("active_runs", format!("SELECT id, thread_id, state, error, started_at, ended_at, chief_comms_mode, chief_silent_handoff FROM runs WHERE state IN {ACTIVE_STATES}"), vec![]),
        ("events_after", "SELECT thread_id, seq, run_id, ts, event FROM thread_events WHERE thread_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3".into(), vec![s("t1"), i(0), i(100)]),
        ("run_events_after", "SELECT thread_id, seq, run_id, ts, event FROM thread_events WHERE thread_id = ?1 AND run_id = ?2 AND seq > ?3 ORDER BY seq LIMIT ?4".into(), vec![s("t1"), s("r1"), i(0), i(100)]),
        ("events_of_run", "SELECT event FROM thread_events WHERE run_id = ?1 ORDER BY seq".into(), vec![s("r1")]),
        ("search_messages_page", "SELECT m.thread_id, t.title, t.project_id, m.message_id, m.seq, m.role, m.ts, m.text, m.run_key FROM thread_messages m JOIN threads t ON t.id = m.thread_id WHERE (t.archived_at IS NOT NULL) = ?1 AND NOT (m.role = 'user' AND LTRIM(m.text, ' ' || char(9) || char(10) || char(13)) LIKE '<crew-chief-nudge%') AND m.text LIKE ?2 ESCAPE '\\' ORDER BY m.ts DESC, m.seq DESC, m.thread_id ASC, m.run_key ASC, m.message_id ASC LIMIT ?3".into(), vec![i(0), s("%needle%"), i(500)]),
        ("approvals_for_thread", "SELECT * FROM approvals WHERE thread_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 200".into(), vec![s("t1")]),
        ("pending_for_thread", "SELECT * FROM approvals WHERE thread_id = ?1 AND state = 'pending' ORDER BY created_at".into(), vec![s("t1")]),
        ("crew_could_not_stop", "SELECT t.*, th.project_id AS lead_project, a.ts AS failed_at FROM crew_tasks t JOIN audit_events a ON a.id = (SELECT MAX(f.id) FROM audit_events f WHERE f.target = t.id AND f.action = 'crew.task.cancel_failed') LEFT JOIN crew_runs r ON r.task_id = t.id LEFT JOIN threads th ON th.id = r.lead_thread_id WHERE t.state NOT IN ('passed', 'stopped') AND NOT EXISTS (SELECT 1 FROM audit_events c WHERE c.target = t.id AND c.id > a.id AND c.action IN ('crew.task.cancelled', 'crew.task.stop_retried')) ORDER BY t.updated_at DESC, t.id".into(), vec![]),
        ("crew_tasks_in_states", "SELECT t.*, th.project_id AS lead_project, r.lead_thread_id AS lead_thread_id FROM crew_tasks t LEFT JOIN crew_runs r ON r.task_id = t.id LEFT JOIN threads th ON th.id = r.lead_thread_id WHERE t.state IN (?1, ?2) ORDER BY t.updated_at DESC, t.id".into(), vec![s("running"), s("needs_person")]),
        ("list_audit_by_action", "SELECT id, ts, actor, action, target, decision, source, thread_id, run_id, detail FROM audit_events WHERE action = ?1 AND (?2 IS NULL OR thread_id = ?2) ORDER BY id DESC LIMIT ?3".into(), vec![s("crew.task.cancel_failed"), SqlValue::Null, i(100)]),
        ("latest_custom_event_row", "SELECT thread_id, seq, run_id, ts, event FROM thread_events WHERE thread_id = ?1 AND json_extract(event, '$.name') = ?2 ORDER BY seq DESC LIMIT 1".into(), vec![s("t1"), s("occupancy")]),
        ("recover_orphan_runs", format!("SELECT id, thread_id, state, stop_requested FROM runs WHERE state IN {ACTIVE_STATES} AND owner_epoch <> ?1"), vec![s("epoch-a")]),
        ("run_usage_totals_since", "SELECT r.rowid, r.thread_id, r.engine, r.engine_session, COALESCE(r.ended_at, r.started_at) AS at, r.usage FROM runs r WHERE r.usage IS NOT NULL AND COALESCE(r.ended_at, r.started_at) >= ?1 AND NOT EXISTS (SELECT 1 FROM usage_requests u WHERE u.run = r.id AND u.operation = 'billable')".into(), vec![s("2026-01-01")]),
        ("usage_requests_cumulative", effective_page_sql(), vec![SqlValue::Null, SqlValue::Null, i(10)]),
    ];
    q.into_iter()
        .map(|(n, sql, args)| (n, explain(store, &sql, args)))
        .collect()
}

type SeedIds = (String, String, String);

/// Seeds a migrated store with batched inserts inside a single transaction.
pub(super) fn seed_perf_db(
    p: &Path,
    nt: usize,
    nc: usize,
    ne: usize,
    nm: usize,
    na: usize,
) -> SeedIds {
    let nt = nt.max(2);
    let store = Store::open(p, "perf-seed").unwrap();
    let ev = serde_json::to_string(&delta()).unwrap();
    let id = |k: &str, i: usize| format!("{k}-{i:06}");
    let ts = |i: usize| format!("2026-01-01T00:{:02}:{:02}Z", (i / 60) % 60, i % 60);
    let mut conn = store.writer();
    let tx = conn.transaction().unwrap();
    let p_sql = "INSERT INTO projects (id, name, path, trusted, is_git, created_at) VALUES ('p-perf', 'perf', '/perf', 1, 1, ?1)";
    tx.execute(p_sql, [ts(0)]).unwrap();
    let nseq = (ne / nt + 2) as i64;
    let t_sql = "INSERT INTO threads (id, project_id, title, engine, cwd, next_seq, created_at, updated_at, unread) VALUES (?1, 'p-perf', ?2, 'fake', '/perf', ?3, ?4, ?4, ?5)";
    let r_sql = "INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, ended_at) VALUES (?1, ?2, 'fake', 'completed', 'perf-seed', ?3, ?3)";
    let a_sql = "INSERT INTO approvals (id, thread_id, run_id, engine, kind, target, summary, detail, state, created_at) VALUES (?1, ?2, ?3, 'fake', 'command', 'ls', 'ls', '{}', 'pending', ?4)";
    let e_sql =
        "INSERT INTO thread_events (thread_id, seq, run_id, ts, event) VALUES (?1, ?2, ?3, ?4, ?5)";
    let m_sql = "INSERT INTO thread_messages (thread_id, run_key, message_id, seq, role, ts, text) VALUES (?1, ?2, ?3, ?4, 'assistant', ?5, ?6)";
    let ct_sql = "INSERT INTO crew_tasks (id, crew_id, run_id, state, created_at, updated_at) VALUES (?1, 'crew-perf', ?2, ?3, ?4, ?4)";
    let cr_sql =
        "INSERT INTO crew_runs (task_id, lead_thread_id, member) VALUES (?1, ?2, 'worker')";
    let au_sql = "INSERT INTO audit_events (ts, actor, action, target, source, thread_id, detail) VALUES (?1, 'tester', ?2, ?3, 'local', ?4, '{}')";
    {
        let (mut ts1, mut rs1) = (tx.prepare(t_sql).unwrap(), tx.prepare(r_sql).unwrap());
        let mut as1 = tx.prepare(a_sql).unwrap();
        for i in 0..nt {
            let (tid, rid, s) = (id("t", i), id("r", i), ts(i));
            ts1.execute((&tid, format!("T{i}"), nseq, &s, (i % 2) as i64))
                .unwrap();
            rs1.execute((&rid, &tid, &s)).unwrap();
            as1.execute((id("a", i), &tid, &rid, &s)).unwrap();
        }
        let act_sql = "INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at) VALUES ('r-active', 't-000000', 'fake', 'running', 'perf-bench', ?1)";
        tx.execute(act_sql, [ts(1)]).unwrap();
        let (mut es1, mut ms1) = (tx.prepare(e_sql).unwrap(), tx.prepare(m_sql).unwrap());
        for i in 0..ne {
            let (t, seq) = (i % nt, (i / nt) as i64 + 1);
            es1.execute((id("t", t), seq, id("r", t), ts(i), &ev))
                .unwrap();
        }
        for i in 0..nm {
            let t = i % nt;
            let txt = ["perf needle payload", "routine status"][usize::from(i % 10 != 0)];
            ms1.execute((id("t", t), id("r", t), id("m", i), i as i64 + 1, ts(i), txt))
                .unwrap();
        }
        let (mut cts, mut crs) = (tx.prepare(ct_sql).unwrap(), tx.prepare(cr_sql).unwrap());
        for i in 0..nc {
            let (tid, s) = (id("sha256:task", i), ts(i));
            let st = ["failed", "passed"][usize::from(i % 10 != 0)];
            cts.execute((&tid, id("cr", i), st, &s)).unwrap();
            crs.execute((&tid, id("t", i % nt))).unwrap();
        }
        let mut aus = tx.prepare(au_sql).unwrap();
        for i in 0..na {
            let act = ["run.admit", "crew.task.cancel_failed"][usize::from(i % 20 == 0 && nc > 0)];
            let tgt = id("sha256:task", i % nc.max(1));
            aus.execute((ts(i), act, &tgt, id("t", i % nt))).unwrap();
        }
    }
    tx.commit().unwrap();
    ("t-000000".into(), "r-000000".into(), "r-active".into())
}

fn ms<T>(f: impl FnOnce() -> T) -> (f64, T) {
    let t0 = Instant::now();
    let out = f();
    (t0.elapsed().as_secs_f64() * 1000.0, out)
}

fn ms_vec<T>(f: impl FnOnce() -> Vec<T>) -> f64 {
    let (t, v) = ms(f);
    assert!(!v.is_empty());
    t
}

fn pragma<T: rusqlite::types::FromSql>(c: &rusqlite::Connection, p: &str) -> T {
    c.query_row(&format!("PRAGMA {p}"), [], |r| r.get(0))
        .unwrap()
}

fn events_of_run_vec(s: &Store, rid: &str) -> Vec<String> {
    let conn = s.reader();
    let mut st = conn
        .prepare("SELECT event FROM thread_events WHERE run_id = ?1 ORDER BY seq")
        .unwrap();
    st.query_map([rid], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn has_bare_table_scan(plan: &str) -> bool {
    plan.lines().any(|line| {
        let trimmed = line.trim();
        trimmed.starts_with("SCAN ")
            && !trimmed.contains("USING INDEX ")
            && !trimmed.contains("USING COVERING INDEX ")
    })
}

#[test]
fn explain_hot_queries_harness_runs_and_pins_cumulative_index() {
    let f = fixture();
    let plans = hot_query_plans(&f.store);
    assert_eq!(plans.len(), 21);
    let expected_indexes: &[(&str, &str)] = &[
        ("list_threads_live_all", "threads_live_all"),
        ("list_threads_live_by_project", "threads_live_by_project"),
        ("list_threads_archived_all", "threads_archived_all"),
        (
            "list_threads_archived_by_project",
            "threads_archived_by_project",
        ),
        ("list_active_run_threads", "runs_one_active"),
        ("unread_threads", "threads_unread_live"),
        ("with_run_state_latest", "runs_by_thread_latest"),
        ("active_runs", "runs_one_active"),
        ("events_of_run", "thread_events_by_run"),
        ("search_messages_page", "thread_messages_by_time_seq"),
        ("approvals_for_thread", "approvals_by_thread"),
        ("pending_for_thread", "approvals_by_thread"),
        ("crew_could_not_stop", "audit_events_by_target_action"),
        ("crew_tasks_in_states", "crew_tasks_by_state_updated"),
        ("list_audit_by_action", "audit_events_by_action"),
        ("recover_orphan_runs", "runs_one_active"),
        ("run_usage_totals_since", "runs_with_usage"),
        ("usage_requests_cumulative", "usage_requests_cumulative"),
    ];
    for (name, plan) in &plans {
        assert!(!plan.is_empty(), "{name} returned empty plan");
        if !matches!(*name, "crew_could_not_stop" | "usage_requests_cumulative") {
            assert!(
                !has_bare_table_scan(plan),
                "{name} performed bare table SCAN:\n{plan}"
            );
        } else if *name == "crew_could_not_stop" {
            assert!(
                !plan.contains("SCAN f") && !plan.contains("SCAN c"),
                "crew_could_not_stop scanned audit_events:\n{plan}"
            );
        }
        if !matches!(*name, "crew_could_not_stop" | "crew_tasks_in_states") {
            assert!(
                !plan.contains("USE TEMP B-TREE"),
                "{name} spilled to TEMP B-TREE:\n{plan}"
            );
        }
    }
    for (name, index) in expected_indexes {
        let plan = &plans
            .iter()
            .find(|(q, _)| q == name)
            .unwrap_or_else(|| panic!("missing plan for {name}"))
            .1;
        assert!(plan.contains(index), "{name} missing {index}:\n{plan}");
    }
    let sql = "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'";
    let tables: i64 = f.store.reader().query_row(sql, [], |r| r.get(0)).unwrap();
    let j: String = pragma(&f.store.reader(), "journal_mode");
    assert!(
        tables > 100 && j.eq_ignore_ascii_case("wal"),
        "tables={tables} journal={j}"
    );
}

#[test]
fn seed_perf_db_smoke() {
    let dir = TempDir::new();
    let db = dir.path().join("smoke.sqlite3");
    let (tid, rid, active_rid) = seed_perf_db(&db, 2, 2, 4, 4, 2);
    let store = Store::open(&db, "perf-bench").unwrap();
    assert_eq!(store.list_threads(None, false).unwrap().len(), 2);
    let evs = store.run_events_after(&tid, &rid, 0, 10).unwrap();
    assert!(!evs.is_empty() && !store.crew_could_not_stop(None, None).unwrap().is_empty());
    assert!(store.unread_threads().unwrap() > 0);
    store.append_run_event(&active_rid, &delta()).unwrap();
}

fn bench_scale(label: &str, nt: usize, nc: usize, ne: usize, nm: usize, na: usize) -> Value {
    let dir = TempDir::new();
    let db = dir.path().join("perf.sqlite3");
    let (tid, rid, active_rid) = seed_perf_db(&db, nt, nc, ne, nm, na);
    let (open_ms, store) = ms(|| Store::open(&db, "perf-bench").unwrap());
    let (qc_ms, ok) = ms(|| pragma::<String>(&store.reader(), "quick_check(1)"));
    assert_eq!(ok.to_ascii_lowercase(), "ok");
    let (sync, temp) = {
        let w = store.writer();
        (
            pragma::<i64>(&w, "synchronous"),
            pragma::<i64>(&w, "temp_store"),
        )
    };
    let mut ls = [0, 1, 2].map(|_| ms_vec(|| store.list_threads(None, false).unwrap()));
    ls.sort_by(f64::total_cmp);
    let (sc, mut cur) = (SearchScope::default(), SearchCursor::default());
    let search = || {
        store
            .search_messages_page("needle", &sc, &mut cur, 500)
            .unwrap()
            .hits
    };
    let search_ms = ms_vec(search);
    let run_ev_ms = ms_vec(|| store.run_events_after(&tid, &rid, 0, 500).unwrap());
    let ev_run_ms = ms_vec(|| events_of_run_vec(&store, &rid));
    let app_ms = ms_vec(|| store.approvals_for_thread(&tid).unwrap());
    let cns_ms = ms_vec(|| store.crew_could_not_stop(None, None).unwrap());
    let (unr_ms, unr) = ms(|| store.unread_threads().unwrap());
    assert!(unr > 0);
    let ev: AgUiEvent = delta();
    let app = || (0..500).for_each(|_| drop(store.append_run_event(&active_rid, &ev).unwrap()));
    let append_ms = ms(app).0;
    json!({
        "scale": label, "threads": nt, "crew_tasks": nc, "events": ne, "messages": nm, "audit": na,
        "synchronous": sync, "temp_store": temp, "quick_check_ms": qc_ms, "store_open_ms": open_ms,
        "list_threads_p50_ms": ls[1], "list_threads_p95_ms": ls[2], "search_messages_page_ms": search_ms,
        "run_events_after_ms": run_ev_ms, "events_of_run_ms": ev_run_ms, "approvals_for_thread_ms": app_ms,
        "crew_could_not_stop_ms": cns_ms, "unread_threads_ms": unr_ms, "append_run_event_500_ms": append_ms
    })
}

#[test]
#[ignore = "seeded scaling baseline; run explicitly (#4791)"]
fn perf_baseline_seeded_report() {
    let full = std::env::var("ORBYN_PERF_SCALE").as_deref() == Ok("full");
    let hi = if full {
        ("full", 500, 500, 100_000, 20_000, 50_000)
    } else {
        ("medium", 500, 500, 20_000, 5_000, 10_000)
    };
    let scales = [("small", 50, 50, 2_000, 500, 1_000), hi]
        .map(|(l, nt, nc, ne, nm, na)| bench_scale(l, nt, nc, ne, nm, na));
    println!("PERF_STORE_BASELINE_JSON={}", json!({ "scales": scales }));
}

unsafe extern "C" fn trace_stmt_cb(
    event: std::ffi::c_uint,
    ctx: *mut std::ffi::c_void,
    _: *mut std::ffi::c_void,
    _: *mut std::ffi::c_void,
) -> std::ffi::c_int {
    if event == rusqlite::ffi::SQLITE_TRACE_STMT as std::ffi::c_uint {
        // SAFETY: `ctx` points to a heap-pinned `AtomicUsize` live until `clear_trace` runs.
        unsafe { &*(ctx as *const AtomicUsize) }.fetch_add(1, Ordering::Relaxed);
    }
    0
}

fn set_stmt_trace(conn: &mut rusqlite::Connection, hits: Option<&AtomicUsize>) {
    let (mask, cb, ctx) = match hits {
        Some(h) => (
            rusqlite::ffi::SQLITE_TRACE_STMT as std::ffi::c_uint,
            Some(trace_stmt_cb as unsafe extern "C" fn(_, _, _, _) -> _),
            std::ptr::from_ref(h).cast_mut().cast(),
        ),
        None => (0, None, std::ptr::null_mut()),
    };
    // SAFETY: `ctx` is either null (`mask == 0`) or outlives all queries until cleared.
    unsafe { rusqlite::ffi::sqlite3_trace_v2(conn.handle(), mask, cb, ctx) };
}

fn count_reader_stmts<T>(store: &Store, f: impl FnOnce() -> T) -> (usize, T) {
    struct Clear<'a>(&'a Store, Box<AtomicUsize>);
    impl Drop for Clear<'_> {
        fn drop(&mut self) {
            let (mut r1, mut r2) = (self.0.reader(), self.0.reader());
            set_stmt_trace(&mut r1, None);
            set_stmt_trace(&mut r2, None);
        }
    }
    let guard = Clear(store, Box::new(AtomicUsize::new(0)));
    {
        let (mut r1, mut r2) = (store.reader(), store.reader());
        set_stmt_trace(&mut r1, Some(&guard.1));
        set_stmt_trace(&mut r2, Some(&guard.1));
    }
    let out = f();
    (guard.1.load(Ordering::Relaxed), out)
}

#[test]
fn list_threads_family_and_pr_links_stay_within_two_queries_at_50_and_500() {
    for n in [50usize, 500] {
        let dir = TempDir::new();
        let db = dir.path().join(format!("q-{n}.sqlite3"));
        seed_perf_db(&db, n, 0, 0, 0, 0);
        let store = Store::open(&db, "perf-q").unwrap();
        {
            let mut w = store.writer();
            let tx = w.transaction().unwrap();
            tx.execute_batch(&format!(
                "INSERT INTO profile_applications (scope_kind, scope_id, profile_id, name_at_apply, revision_at_apply, customized, applied_at)
                 VALUES ('thread', 't-000000', 'prof-1', 'Fast', 1, 1, '2026-01-01T00:00:00Z');
                 INSERT INTO pull_watches (thread_id, repo_id, number, created_at) VALUES ('t-000000', 'p-perf', 42, '2026-01-01T00:00:00Z');
                 INSERT INTO issue_watches (thread_id, tracker, scope, issue_key, created_at) VALUES ('t-000001', 'github', 'o/r', '#1', '2026-01-01T00:00:00Z');
                 INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, ended_at, chief_silent_handoff)
                 VALUES ('r-silent', 't-000001', 'fake', 'completed', 'perf-q', '2026-01-02T00:00:00Z', '2026-01-02T00:00:00Z', 1);
                 UPDATE threads SET parent_thread_id = 't-000000', relation = 'subagent' WHERE id <> 't-000000';
                 UPDATE threads SET handoff = '{{\"big\":\"{}\"}}' WHERE id = 't-000000';
                 INSERT INTO projects (id, name, path, trusted, is_git, created_at) VALUES ('p-other', 'other', '/other', 1, 1, '2026-01-01T00:00:00Z');
                 INSERT INTO threads (id, project_id, title, engine, cwd, next_seq, created_at, updated_at)
                 VALUES ('t-other-active', 'p-other', 'Other', 'fake', '/other', 1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at) VALUES ('r-other-active', 't-other-active', 'fake', 'running', 'perf-q', '2026-01-01T00:00:00Z');",
                "x".repeat(32_768)
            )).unwrap();
            let mut pr = tx.prepare("INSERT INTO thread_pull_requests (thread_id, repo_id, number, url, title, state, head, base) VALUES (?1, 'p-perf', 42, 'u', 't', 'open', 'h', 'b')").unwrap();
            (0..n).for_each(|i| {
                let _ = pr.execute([format!("t-{i:06}")]).unwrap();
            });
            drop(pr);
            tx.commit().unwrap();
        }
        let (q_all, all) = count_reader_stmts(&store, || store.list_threads(None, false).unwrap());
        let (q_proj, by_proj) = count_reader_stmts(&store, || {
            store.list_threads(Some("p-perf"), false).unwrap()
        });
        let (q_fam, fam) = count_reader_stmts(&store, || store.thread_family("t-000001").unwrap());
        let (q_pr, linked) = count_reader_stmts(&store, || {
            store
                .threads_linked_to_repo_pull("p-perf", "p-perf", 42)
                .unwrap()
        });
        let (q_has, has) =
            count_reader_stmts(&store, || store.project_has_threads("p-perf").unwrap());
        let (q_act, active) =
            count_reader_stmts(&store, || store.list_active_run_threads().unwrap());
        assert_eq!(
            (all.len(), by_proj.len(), fam.threads.len(), linked.len()),
            (n + 1, n, n, n)
        );
        assert!(has && !store.project_has_threads("missing").unwrap());
        assert_eq!(
            active.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["t-000000", "t-other-active"]
        );
        assert!(
            [q_all, q_proj, q_fam, q_pr]
                .into_iter()
                .all(|q| (1..=2).contains(&q))
                && q_has == 1
                && q_act == 1,
            "n={n}: q_all={q_all} q_proj={q_proj} q_fam={q_fam} q_pr={q_pr} q_has={q_has} q_act={q_act}"
        );
        let t0 = all.iter().find(|t| t.id == "t-000000").unwrap();
        let t1 = all.iter().find(|t| t.id == "t-000001").unwrap();
        assert!(
            t0.active_run.is_some()
                && t0.lifecycle.as_ref().unwrap().watching
                && t0.profile_application.is_some()
        );
        assert!(
            t1.active_run.is_none()
                && t1.last_run_silent_handoff == Some(true)
                && t1.lifecycle.as_ref().unwrap().watching
        );
        for item in [t0, t1] {
            assert_eq!(item, &store.thread(&item.id).unwrap());
        }
    }
}

fn count_writer_stmts<T>(store: &Store, f: impl FnOnce() -> T) -> (usize, T) {
    struct Clear<'a>(&'a Store, Box<AtomicUsize>);
    impl Drop for Clear<'_> {
        fn drop(&mut self) {
            set_stmt_trace(&mut self.0.writer(), None);
        }
    }
    let guard = Clear(store, Box::new(AtomicUsize::new(0)));
    set_stmt_trace(&mut store.writer(), Some(&guard.1));
    let out = f();
    (guard.1.load(Ordering::Relaxed), out)
}

#[test]
fn crew_lessons_and_proposals_reads_use_reader_without_write_tx() {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("lessons.sqlite3"), "perf-l").unwrap();
    let fp = "a".repeat(64);
    let lesson = store
        .write_crew_lesson(crate::NewCrewLesson {
            scope: "repo".into(),
            project_id: Some("p1".into()),
            source: "fingerprint".into(),
            check_kind: Some("command".into()),
            path_class: Some("src".into()),
            text: "Run cargo test.".into(),
            fingerprint: Some(fp.clone()),
            evidence: vec![],
            edited_by_person: false,
            names_path: false,
            seen_count: None,
            window_days: None,
            correction_subtype: None,
        })
        .unwrap()
        .unwrap();
    store.delete_crew_lesson(&lesson.id, lesson.rev).unwrap();
    store
        .writer()
        .execute(
            "UPDATE crew_lessons SET deleted_at = ?1 WHERE id = ?2",
            [
                crate::util::format_unix(crate::util::unix_now() - 60),
                lesson.id.clone(),
            ],
        )
        .unwrap();
    let (writer_stmts, ()) = count_writer_stmts(&store, || {
        assert!(store.crew_lessons("repo", Some("p1")).unwrap().is_empty());
        assert!(
            store
                .crew_lessons_for_brief("repo", Some("p1"))
                .unwrap()
                .is_empty()
        );
        assert_eq!(store.crew_lesson(&lesson.id).unwrap(), None);
        assert_eq!(
            store.crew_lesson_including_deleted(&lesson.id).unwrap(),
            None
        );
        assert_eq!(store.crew_lessons_counts("p1").unwrap(), (0, 0, 0));
        assert!(store.crew_use_lessons("p1").unwrap());
        assert!(store.skill_proposals("p1").unwrap().is_empty());
        assert_eq!(store.skill_proposal("missing").unwrap(), None);
        assert!(store.crew_group_ready("p1").unwrap().is_empty());
    });
    assert_eq!(writer_stmts, 0);
    let (purge_stmts, purged) =
        count_writer_stmts(&store, || store.purge_expired_crew_lessons().unwrap());
    assert!(purge_stmts > 0 && purged == vec![lesson.id]);
    let forgotten: i64 = store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM crew_lessons_forgotten WHERE fingerprint = ?1",
            [fp],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(forgotten, 1);
}

#[test]
fn paged_cross_thread_search_preserves_tied_ts_and_seq() {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("search.sqlite3"), "epoch-a").unwrap();
    let project = store
        .add_project(crate::NewProject {
            path: "/repo",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    for idx in 0..3 {
        let t = store
            .create_thread(crate::NewThread {
                project_id: project.id.clone(),
                title: format!("thread-{idx}"),
                engine: "fake".into(),
                model: None,
                cwd: "/repo".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        store
            .writer()
            .execute(
                "INSERT INTO thread_messages (thread_id, run_key, message_id, seq, role, ts, text)
                 VALUES (?1, 'run-1', 'msg-1', 1, 'assistant', '2026-12-04T10:00:00Z', 'shared needle 登录 hit')",
                [&t.id],
            )
            .unwrap();
    }

    let scope = SearchScope::default();
    for query in ["needle", "登录"] {
        let full = store.search_messages(query, &scope).unwrap();
        assert_eq!(full.hits.len(), 3, "query={query}");
        let mut cursor = SearchCursor::default();
        let mut paged = Vec::new();
        while !cursor.done() {
            paged.extend(
                store
                    .search_messages_page(query, &scope, &mut cursor, 1)
                    .unwrap()
                    .hits,
            );
        }
        let paged_ids: Vec<&str> = paged.iter().map(|h| h.thread_id.as_str()).collect();
        let full_ids: Vec<&str> = full.hits.iter().map(|h| h.thread_id.as_str()).collect();
        assert_eq!(paged_ids, full_ids, "query={query}");
    }
}
