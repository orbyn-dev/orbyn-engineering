//! O(1) query-count budgets, parity, and latency checks for batched Crew Flow reads (#4798).

use std::collections::BTreeMap;
use std::time::Instant;

use orbyn_contracts::{CrewHash, CrewObject, FlowFilter, canonical_json};
use orbyn_store::SQL_IN_CHUNK;
use rusqlite::{Connection, ToSql};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::cells::{cells, in_filter};
use super::{Facts, flow_row};
use crate::CoreConfig;
use crate::app::Core;
use crate::crew::Page;
use crate::crew::flow::scrub::Scrub;
use crate::crew::needs_you::Scope;
use crate::testing::TempDir;

fn ex(name: &str) -> Value {
    let d = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/crew/protocol/schemas/examples"
    );
    serde_json::from_str(&std::fs::read_to_string(format!("{d}/{name}.json")).unwrap()).unwrap()
}

fn h(seed: &str) -> String {
    let hex: String = Sha256::digest(seed.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    CrewHash::new(format!("sha256:{hex}"))
        .unwrap()
        .as_str()
        .to_owned()
}

fn stamp(mut v: Value, tid: &str, rid: &str, salt: usize) -> (String, String) {
    let pairs: &[(&str, &str)] = match v["type"].as_str().unwrap() {
        "brief" => &[("outcome", &format!("O-{salt}"))],
        "evidence" => &[("run_id", rid), ("proves", &format!("o-{salt}"))],
        "gate" => &[
            ("run_id", rid),
            ("subject", tid),
            ("reason", &format!("g-{salt}")),
        ],
        "result" => &[
            ("run_id", rid),
            ("brief", tid),
            ("summary", &format!("r-{salt}")),
        ],
        _ => &[("brief", tid), ("model", &format!("m-{salt}"))],
    };
    for (k, s) in pairs {
        v[k] = (*s).into();
    }
    let id = serde_json::from_value::<CrewObject>(v.clone())
        .unwrap()
        .computed_id()
        .unwrap();
    v["id"] = id.as_str().into();
    (id.as_str().to_owned(), canonical_json(&v).unwrap())
}

pub(super) fn seed_crew_flow(count: usize, with_reviews: bool) -> (TempDir, Core) {
    let dir = TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    cfg.engines.known_engine_ids = Some(Vec::new());
    cfg.crew_preview = true;
    let core = Core::open(cfg).unwrap();
    let mut conn = Connection::open(dir.path().join("data/orbyn.sqlite3")).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    let tx = conn.transaction().unwrap();
    let (b, ev, g, res, rt, f0) = (
        ex("brief.valid.basic"),
        ex("evidence.valid.test-pass"),
        ex("gate.valid.checks-by-code"),
        ex("result.valid.passed"),
        ex("route-decision.valid.explicit"),
        ex("finding.valid.basic"),
    );
    let qobj = [
        (
            "INSERT INTO crew_evidence VALUES (?1,?2,'c1','pass',?3)",
            &ev,
        ),
        (
            "INSERT INTO crew_gates VALUES (?1,?2,'checks','pass',?3)",
            &g,
        ),
        (
            "INSERT INTO crew_results VALUES (?1,?2,'passed',1,?3)",
            &res,
        ),
        (
            "INSERT INTO crew_route_decisions VALUES (?1,?2,'claude','person',?3)",
            &rt,
        ),
    ];
    let commit = "a".repeat(40);
    let states = ["passed", "needs_person", "stopped", "running", "routed"];
    let put = |q: &str, p: &[&dyn ToSql]| {
        tx.execute(q, p).unwrap();
    };
    let qt = "INSERT INTO crew_tasks (id,crew_id,run_id,state,created_at,updated_at) VALUES (?1,'crew-01',?2,?3,?4,?4)";
    let qr = "INSERT INTO crew_runs (task_id,lead_thread_id,member,last_report_run,attempts) VALUES (?1,'lead-1',?2,?3,1)";
    for i in 0..count {
        let rid = format!("run-{i:04}");
        let (tid, bb) = stamp(b.clone(), "", &rid, i);
        let ts = format!(
            "2026-01-01T{:02}:{:02}:{:02}Z",
            i / 3600,
            (i / 60) % 60,
            i % 60
        );
        put(qt, &[&tid, &rid, &states[i % states.len()], &ts]);
        put("INSERT INTO crew_briefs VALUES (?1,?2)", &[&tid, &bb]);
        put(qr, &[&tid, &format!("worker-{}", i % 3), &rid]);
        for (q, o) in &qobj {
            let (oid, ob) = stamp((*o).clone(), &tid, &rid, i);
            put(q, &[&oid, &tid, &ob]);
        }
        if i % 3 == 0 {
            put(
                "INSERT INTO crew_manual_checks (task_id,check_id,state,waiting_unix) VALUES (?1,'mc-1','awaiting',10)",
                &[&tid],
            );
            put(
                "INSERT INTO crew_merge_queue VALUES (?1,'crew-01','/r','main',?2,'waiting','high','[]','[]','[]','claude',1,1,'full',NULL,0,1,1)",
                &[&tid, &commit],
            );
        }
        if with_reviews && i % 2 == 0 {
            let (rtid, rrid) = (h(&format!("rev-task-{i}")), format!("rev-run-{i:04}"));
            put(qt, &[&rtid, &rrid, &"passed", &ts]);
            put(qr, &[&rtid, &"reviewer", &rrid]);
            put(
                "INSERT INTO crew_reviews (task_id,subject_id,lane,role,round,commit_id,created_at) VALUES (?1,?2,'correctness','review',1,?3,?4)",
                &[&rtid, &tid, &commit, &ts],
            );
            let mut fv = f0.clone();
            fv["run_id"] = rrid.into();
            let fid = serde_json::from_value::<CrewObject>(fv.clone())
                .unwrap()
                .computed_id()
                .unwrap();
            fv["id"] = fid.as_str().into();
            put(
                "INSERT INTO crew_findings VALUES (?1,?2,?3,'correctness',1,'fp',?4)",
                &[&fid.as_str(), &rtid, &tid, &canonical_json(&fv).unwrap()],
            );
        }
    }
    tx.commit().unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    drop(conn);
    (dir, core)
}

#[tokio::test]
async fn crew_flow_batch_o1_queries_parity_and_latency() {
    assert_eq!(SQL_IN_CHUNK, 500);
    let (_d50, c50) = seed_crew_flow(50, true);
    let t50 = c50.store.crew_work_tasks("crew-01", 500).unwrap();
    assert_eq!(t50.len(), 50);

    c50.store.reset_batch_query_count();
    let f50 = c50.flow_facts_batch(t50.clone()).unwrap();
    let q50 = c50.store.batch_query_count();
    assert!(
        q50 > 0 && q50 <= 25,
        "expected O(1) <= 25 queries, got {q50}"
    );

    let single_50: BTreeMap<String, Facts> = t50
        .iter()
        .map(|t| (t.id.clone(), c50.flow_facts(t.clone()).unwrap()))
        .collect();
    let red = c50.display_redactor().unwrap();
    let scrub = Scrub::of_crew(&c50, &red, "crew-01").unwrap();
    for bf in &f50 {
        let sf = &single_50[&bf.task.id];
        assert!(
            bf.review == sf.review
                && bf.brief == sf.brief
                && bf.run == sf.run
                && bf.route == sf.route
        );
        assert!(bf.entry == sf.entry && bf.record == sf.record && bf.fixes == sf.fixes);
        assert!(bf.build_evidence == sf.build_evidence && bf.build_gates == sf.build_gates);
        assert_eq!(
            flow_row(bf, cells(bf, None), &scrub),
            flow_row(sf, cells(sf, None), &scrub)
        );
    }

    let p50 = Page::new(Some(50), None).unwrap();
    let list = c50
        .crew_flow_tasks("crew-01", None, None, None, p50)
        .unwrap();
    assert_eq!(list.counts.all, 50);
    let ny = f50
        .iter()
        .filter(|f| in_filter(&cells(f, None), &f.task.state, FlowFilter::NeedsYou))
        .count() as u32;
    assert_eq!(list.counts.needs_you, ny);
    let ny_flags: Vec<bool> = list
        .tasks
        .iter()
        .map(|r| in_filter(&r.cells, &r.state, FlowFilter::NeedsYou))
        .collect();
    assert!(
        ny_flags.windows(2).all(|w| w[0] >= w[1]),
        "non-needs_you row preceded needs_you"
    );
    let board = c50
        .crew_flow_board("crew-01", None, None, None, None, Some(50), p50)
        .unwrap();
    assert_eq!(board.total, 50);

    let (_d500, c500) = seed_crew_flow(500, true);
    let t500 = c500.store.crew_work_tasks("crew-01", 500).unwrap();
    assert_eq!(t500.len(), 500);
    c500.store.reset_batch_query_count();
    let t0 = Instant::now();
    let batch_500 = c500.flow_facts_batch(t500.clone()).unwrap();
    let bulk_ms = t0.elapsed();
    let q500 = c500.store.batch_query_count();
    assert_eq!((batch_500.len(), q50), (500, q500));

    let t1 = Instant::now();
    for task in &t500 {
        let _ = c500.flow_facts(task.clone()).unwrap();
    }
    let single_ms = t1.elapsed();
    eprintln!(
        "PERF-P07 flow_facts_batch: q50={q50}, q500={q500}, single_500={single_ms:?}, bulk_500={bulk_ms:?}"
    );

    let (_d50_nr, c50_nr) = seed_crew_flow(50, false);
    let (_d500_nr, c500_nr) = seed_crew_flow(500, false);
    let p200 = Page::new(Some(200), None).unwrap();
    let e2e = |core: &Core| {
        core.store.reset_batch_query_count();
        let ny = core.needs_you_all(Scope::Crew("crew-01")).unwrap().len();
        let q_ny = core.store.batch_query_count();
        core.store.reset_batch_query_count();
        let bd = core
            .crew_flow_board("crew-01", None, None, None, None, Some(50), p200)
            .unwrap()
            .total;
        let q_bd = core.store.batch_query_count();
        (ny, q_ny, bd as usize, q_bd)
    };
    let (ny50, q_ny50, bd50, q_bd50) = e2e(&c50_nr);
    let (ny500, q_ny500, bd500, q_bd500) = e2e(&c500_nr);
    assert_eq!((bd50, bd500), (50, 500));
    assert!(ny50 > 0 && ny500 > ny50 && q_ny50 == q_ny500 && q_bd50 == q_bd500);
    c50_nr.store.reset_batch_query_count();
    let m50 = c50_nr.crew_flow_map("crew-01").await.unwrap();
    let q_map50 = c50_nr.store.batch_query_count();
    c500_nr.store.reset_batch_query_count();
    let m500 = c500_nr.crew_flow_map("crew-01").await.unwrap();
    let q_map500 = c500_nr.store.batch_query_count();
    assert!(!m50.nodes.is_empty() && !m500.nodes.is_empty() && q_map50 == q_map500);
    eprintln!("PERF-P07 e2e O(1): q_ny={q_ny500}, q_board={q_bd500}, q_map={q_map500}");
}

#[tokio::test]
async fn crew_flow_task_artifacts_propagates_work_check_store_error() {
    let (_dir, core) = seed_crew_flow(1, false);
    let task_id = core.store.crew_work_tasks("crew-01", 10).unwrap()[0]
        .id
        .clone();
    let db_path = core.config.data_dir.join("orbyn.sqlite3");
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute_batch("DROP TABLE crew_reviews")
        .unwrap();

    let err = core.crew_flow_task_artifacts(&task_id).await.unwrap_err();
    assert!(
        !matches!(err, crate::error::CoreError::NotFound(_)),
        "store error from crew_task_is_work must not be masked as NotFound, got: {err:?}"
    );
}
