//! Batch loader parity, >500-item chunking, and O(1) query budget tests (#4798).

use std::collections::BTreeMap;

use orbyn_contracts::{CrewHash, CrewObject, canonical_json};
use rusqlite::ToSql;
use sha2::{Digest, Sha256};

use crate::crew::SQL_IN_CHUNK;
use crate::tests::fixture;

fn ex(name: &str) -> serde_json::Value {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/crew/protocol/schemas/examples"
    );
    serde_json::from_str(&std::fs::read_to_string(format!("{dir}/{name}.json")).unwrap()).unwrap()
}

fn h(seed: &str) -> CrewHash {
    let hex: String = Sha256::digest(seed.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    CrewHash::new(format!("sha256:{hex}")).unwrap()
}

fn stamp(mut v: serde_json::Value, tid: &str, rid: &str, salt: usize) -> (String, String) {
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

fn eq_v<T: PartialEq + std::fmt::Debug>(m: &BTreeMap<String, Vec<T>>, k: &str, single: Vec<T>) {
    assert_eq!(
        m.get(k).map(Vec::as_slice).unwrap_or(&[]),
        single.as_slice()
    );
}

#[test]
fn crew_batch_loaders_empty_chunked_and_order_parity() {
    assert_eq!(SQL_IN_CHUNK, 500);
    let f = fixture();
    let s = &f.store;
    s.reset_batch_query_count();
    let e: &[String] = &[];
    macro_rules! z {
        ($m:ident) => {
            assert!(s.$m(e).unwrap().is_empty());
        };
    }
    z!(crew_runs_by_tasks);
    z!(crew_briefs_by_tasks);
    z!(crew_evidence_by_tasks);
    z!(crew_gates_by_tasks);
    z!(crew_results_by_tasks);
    z!(crew_route_decisions_by_tasks);
    z!(crew_fixes_by_tasks);
    z!(crew_manual_checks_by_tasks);
    z!(crew_reviews_by_tasks);
    assert_eq!(s.batch_query_count(), 0);

    let tpl = [
        "brief.valid.basic",
        "evidence.valid.test-pass",
        "gate.valid.checks-by-code",
        "result.valid.passed",
        "route-decision.valid.explicit",
    ]
    .map(ex);
    let (qt, qr, qb, qmc, qrv, qfx) = (
        "INSERT INTO crew_tasks (id,crew_id,run_id,state,created_at,updated_at) VALUES (?1,'crew-01',?2,'passed',?3,?3)",
        "INSERT INTO crew_runs (task_id,lead_thread_id,member) VALUES (?1,?2,?3)",
        "INSERT INTO crew_briefs VALUES (?1,?2)",
        "INSERT INTO crew_manual_checks (task_id,check_id,state,waiting_unix) VALUES (?1,?2,'awaiting',?3)",
        "INSERT INTO crew_reviews (task_id,subject_id,lane,role,round,commit_id,created_at) VALUES (?1,?2,'correctness','review',1,?3,?4)",
        "INSERT INTO crew_fixes VALUES (?1,?2,?3,'fp',?4)",
    );
    let qobj = [
        "INSERT INTO crew_evidence VALUES (?1,?2,'c1','pass',?3)",
        "INSERT INTO crew_gates VALUES (?1,?2,'checks','pass',?3)",
        "INSERT INTO crew_results VALUES (?1,?2,'passed',1,?3)",
        "INSERT INTO crew_route_decisions VALUES (?1,?2,'claude','person',?3)",
    ];
    let commit = "a".repeat(40);
    let mut ids = Vec::with_capacity(550);
    {
        let mut conn = s.writer();
        conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        let tx = conn.transaction().unwrap();
        let put = |q: &str, p: &[&dyn ToSql]| {
            tx.execute(q, p).unwrap();
        };
        for i in 0..550usize {
            let rid = format!("run-{i:04}");
            let (tid, bb) = stamp(tpl[0].clone(), "", &rid, i);
            let ts = format!("2026-01-01T00:{:02}:{:02}Z", i / 60, i % 60);
            put(qt, &[&tid, &rid, &ts]);
            put(qb, &[&tid, &bb]);
            put(qr, &[&tid, &f.thread, &format!("m-{i}")]);
            for j in 0..if i < 10 { 2 } else { 1 } {
                let salt = i * 10 + j;
                for (q, o) in qobj.iter().zip(&tpl[1..5]) {
                    let (oid, ob) = stamp(o.clone(), &tid, &rid, salt);
                    put(q, &[&oid, &tid, &ob]);
                }
                put(qmc, &[&tid, &format!("chk-{j}"), &(salt as i64)]);
            }
            if i % 5 == 0 {
                let (fi, fxi) = (
                    h(&format!("f-{i}")).as_str().to_owned(),
                    h(&format!("fix-{i}")).as_str().to_owned(),
                );
                put(qrv, &[&h(&format!("rev-{i}")).as_str(), &tid, &commit, &ts]);
                put(qfx, &[&fi, &tid, &fxi, &ts]);
            }
            ids.push(tid);
        }
        tx.commit().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    }

    let mut dup_ids = ids.clone();
    dup_ids.extend(ids.iter().take(10).cloned());
    s.reset_batch_query_count();
    let runs = s.crew_runs_by_tasks(&dup_ids).unwrap();
    let briefs = s.crew_briefs_by_tasks(&dup_ids).unwrap();
    let ev = s.crew_evidence_by_tasks(&dup_ids).unwrap();
    let gates = s.crew_gates_by_tasks(&dup_ids).unwrap();
    let results = s.crew_results_by_tasks(&dup_ids).unwrap();
    let routes = s.crew_route_decisions_by_tasks(&dup_ids).unwrap();
    let fixes = s.crew_fixes_by_tasks(&dup_ids).unwrap();
    let checks = s.crew_manual_checks_by_tasks(&dup_ids).unwrap();
    let reviews = s.crew_reviews_by_tasks(&dup_ids).unwrap();
    assert_eq!(s.batch_query_count(), 18);
    assert_eq!((runs.len(), briefs.len()), (550, 550));
    for tid in &ids {
        assert_eq!(
            (runs.get(tid).cloned(), briefs.get(tid).cloned()),
            (s.crew_run(tid).unwrap(), s.crew_brief(tid).unwrap())
        );
        eq_v(&ev, tid, s.crew_evidence(tid).unwrap());
        eq_v(&gates, tid, s.crew_gates(tid).unwrap());
        eq_v(&results, tid, s.crew_results(tid).unwrap());
        eq_v(&routes, tid, s.crew_route_decisions(tid).unwrap());
        eq_v(&fixes, tid, s.crew_fixes_of(tid).unwrap());
        eq_v(&checks, tid, s.crew_manual_checks(tid).unwrap());
        eq_v(&reviews, tid, s.crew_reviews_of(tid).unwrap());
    }
}
