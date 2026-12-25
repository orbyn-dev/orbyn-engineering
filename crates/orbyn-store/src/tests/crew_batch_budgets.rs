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

#[test]
fn crew_merge_and_review_batch_loaders_parity() {
    let f = fixture();
    let s = &f.store;
    let e: &[String] = &[];
    s.reset_batch_query_count();
    assert!(
        s.crew_tasks_by_ids(e).unwrap().is_empty()
            && s.crew_merge_entries_by_tasks(e).unwrap().is_empty()
    );
    assert!(
        s.crew_merges_by_tasks(e).unwrap().is_empty()
            && s.existing_background_runs_by_ids(e).unwrap().is_empty()
    );
    assert!(
        s.crew_review_controls_by_tasks(e).unwrap().is_empty()
            && s.crew_added_lanes_by_tasks(e).unwrap().is_empty()
    );
    assert!(
        s.crew_findings_by_tasks(e).unwrap().is_empty()
            && s.crew_finding_dismissals_by_tasks(e).unwrap().is_empty()
    );
    assert!(s.crew_finding_repros_by_findings(e).unwrap().is_empty() && s.batch_query_count() == 0);

    let (b0, f0) = (ex("brief.valid.basic"), ex("finding.valid.basic"));
    let (tid, bb) = stamp(b0, "", "run-m0", 1);
    let mut fval = f0;
    fval["run_id"] = "run-rev".into();
    let fid = serde_json::from_value::<CrewObject>(fval.clone())
        .unwrap()
        .computed_id()
        .unwrap();
    fval["id"] = fid.as_str().into();
    let fb = canonical_json(&fval).unwrap();
    {
        let mut conn = s.writer();
        conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        let tx = conn.transaction().unwrap();
        let put = |q: &str, p: &[&dyn ToSql]| {
            tx.execute(q, p).unwrap();
        };
        put(
            "INSERT INTO crew_tasks (id,crew_id,run_id,state,created_at,updated_at) VALUES (?1,'crew-01','run-m0','passed','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            &[&tid],
        );
        put("INSERT INTO crew_briefs VALUES (?1,?2)", &[&tid, &bb]);
        put(
            "INSERT INTO crew_findings VALUES (?1,?2,?3,'correctness',1,'fp',?4)",
            &[&fid.as_str(), &h("rev").as_str(), &tid, &fb],
        );
        put(
            "INSERT INTO crew_finding_repros VALUES (?1,?2,'{}','2026-01-01T00:00:00Z')",
            &[&fid.as_str(), &tid],
        );
        put(
            "INSERT INTO crew_finding_dismissals VALUES (?1,?2,'correctness','person','ok',10)",
            &[&fid.as_str(), &tid],
        );
        put(
            "INSERT INTO crew_review_controls VALUES ('c1',?1,'correctness',?2,1,'same_engine','waiting','claude','m','core','',999,1)",
            &[&tid, &"a".repeat(40)],
        );
        put(
            "INSERT INTO crew_added_lanes VALUES ('al1',?1,'perf',NULL,NULL,NULL,'now',0,NULL,'queued','person',1,1)",
            &[&tid],
        );
        put(
            "INSERT INTO crew_merge_queue VALUES (?1,'crew-01','/r','main',?2,'waiting','high','[]','[]','[]','claude',1,1,'full',NULL,0,1,1)",
            &[&tid, &"a".repeat(40)],
        );
        put(
            "INSERT INTO crew_merges (task_id,crew_id,repo,branch,before_commit,merge_commit,candidate,risk,reasons,areas,engine,mode,files,lines,proof,not_verified,merged_unix) VALUES (?1,'crew-01','/r','main',?2,?2,?2,'low','[]','[]','claude','full',1,1,'{}','[]',1)",
            &[&tid, &"a".repeat(40)],
        );
        put(
            "INSERT INTO crew_background_runs (id,background_id,state,turns_spent,minutes_spent,budget_turns,budget_minutes,review_waiting,started_at,updated_at) VALUES ('bg-1','crew-01','running',0,0,10,10,0,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
            &[],
        );
        tx.commit().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    }
    let tids = vec![tid.clone(), tid.clone()];
    let fids = vec![fid.as_str().to_owned(), fid.as_str().to_owned()];
    assert_eq!(
        s.crew_tasks_by_ids(&tids).unwrap().get(&tid).cloned(),
        s.crew_task(&tid).unwrap()
    );
    assert_eq!(
        s.crew_merge_entries_by_tasks(&tids)
            .unwrap()
            .get(&tid)
            .cloned(),
        s.merge_entry(&tid).unwrap()
    );
    assert_eq!(
        s.crew_merges_by_tasks(&tids).unwrap().get(&tid).cloned(),
        s.crew_merge(&tid).unwrap()
    );
    assert!(
        s.existing_background_runs_by_ids(&["bg-1".into(), "missing".into()])
            .unwrap()
            .contains("bg-1")
    );
    assert_eq!(
        serde_json::to_value(
            s.crew_review_controls_by_tasks(&tids)
                .unwrap()
                .get(&tid)
                .unwrap()
        )
        .unwrap(),
        serde_json::to_value(s.crew_review_controls(&tid).unwrap()).unwrap()
    );
    assert_eq!(
        s.crew_added_lanes_by_tasks(&tids)
            .unwrap()
            .get(&tid)
            .cloned()
            .unwrap(),
        s.crew_added_lanes(&tid).unwrap()
    );
    assert_eq!(
        s.crew_findings_by_tasks(&tids)
            .unwrap()
            .get(&tid)
            .cloned()
            .unwrap(),
        s.crew_findings_of(&tid).unwrap()
    );
    assert_eq!(
        s.crew_finding_dismissals_by_tasks(&tids)
            .unwrap()
            .get(&tid)
            .cloned()
            .unwrap(),
        s.crew_finding_dismissals(&tid).unwrap()
    );
    assert_eq!(
        s.crew_finding_repros_by_findings(&fids)
            .unwrap()
            .get(fid.as_str())
            .cloned(),
        s.crew_finding_repro(fid.as_str()).unwrap()
    );

    // Verify >500 chunking on Commit 2 loaders.
    let mut big: Vec<String> = (0..550)
        .map(|i| h(&format!("pad-{i}")).as_str().to_owned())
        .collect();
    big.push(tid.clone());
    s.reset_batch_query_count();
    let tk_big = s.crew_tasks_by_ids(&big).unwrap();
    let al_big = s.crew_added_lanes_by_tasks(&big).unwrap();
    assert_eq!(
        (s.batch_query_count(), tk_big.len(), al_big[&tid].len()),
        (4, 1, 1)
    );
}

#[test]
fn misc_store_batch_o1_and_parity() {
    let f = fixture();
    let s = &f.store;
    let project: String = s
        .reader()
        .query_row(
            "SELECT project_id FROM threads WHERE id = ?1",
            [&f.thread],
            |r| r.get(0),
        )
        .unwrap();
    let c0 = "crew-msg";
    let (m0, m1, m2) = (h("m0"), h("m1"), h("m2"));
    let (t0, t1, t2) = (h("tm0"), h("tm1"), h("tm2"));
    {
        let mut conn = s.writer();
        conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        let tx = conn.transaction().unwrap();
        let put = |q: &str, p: &[&dyn ToSql]| {
            tx.execute(q, p).unwrap();
        };
        for (i, (tid, mid, snd, rec)) in [
            (&t0, &m0, "lead", "w0"),
            (&t1, &m1, "lead", "w1"),
            (&t2, &m2, "w1", "lead"),
        ]
        .into_iter()
        .enumerate()
        {
            let ts = format!("2026-01-01T00:00:0{i}Z");
            put(
                "INSERT INTO crew_tasks (id,crew_id,run_id,state,created_at,updated_at) VALUES (?1,?2,?3,'running',?4,?4)",
                &[&tid.as_str(), &c0, &format!("rm-{i}"), &ts],
            );
            if i < 2 {
                put(
                    "INSERT INTO crew_runs (task_id,lead_thread_id,member) VALUES (?1,?2,?3)",
                    &[&tid.as_str(), &f.thread, &format!("m-{i}")],
                );
            }
            let body = format!("{{\"created_at\":\"{ts}\",\"in_reply_to\":null}}");
            put(
                "INSERT INTO crew_messages (id,task_id,recipient,kind,body,sender) VALUES (?1,?2,?3,'tell',?4,?5)",
                &[&mid.as_str(), &tid.as_str(), &rec, &body, &snd],
            );
        }
        put(
            "INSERT INTO crew_deliveries (message_id,recipient,thread_id,mode,at) VALUES (?1,'w1','th','held','2026-01-01T00:00:01Z')",
            &[&m1.as_str()],
        );
        put(
            "INSERT INTO crew_deliveries (message_id,recipient,thread_id,mode,at) VALUES (?1,'w1','th','live','2026-01-01T00:00:02Z')",
            &[&m1.as_str()],
        );
        put(
            "INSERT INTO crew_deliveries (message_id,recipient,thread_id,mode,at) VALUES (?1,'w2','th','live','2026-01-01T00:00:03Z')",
            &[&m1.as_str()],
        );
        put(
            "INSERT INTO crew_deliveries (message_id,recipient,thread_id,mode,at) VALUES (?1,'w1','th','held','2026-01-01T00:00:04Z')",
            &[&m2.as_str()],
        );
        put(
            "INSERT INTO crew_deliveries (message_id,recipient,thread_id,mode,at) VALUES (?1,'w2','th','live','2026-01-01T00:00:05Z')",
            &[&m2.as_str()],
        );
        put(
            "INSERT INTO task_runs (id,task_id,source,started_at,started_unix,thread_id,status,queued_id) VALUES ('tr1','st1','cron','t1',10,NULL,'started','q1')",
            &[],
        );
        put(
            "INSERT INTO task_runs (id,task_id,source,started_at,started_unix,thread_id,status,queued_id) VALUES ('tr2','st1','cron','t2',9,NULL,'started','q2')",
            &[],
        );
        put(
            "INSERT INTO task_runs (id,task_id,source,started_at,started_unix,thread_id,status,queued_id) VALUES ('tr3','st1','cron','t3',8,NULL,'started','q3')",
            &[],
        );
        put(
            "INSERT INTO task_runs (id,task_id,source,started_at,started_unix,thread_id,status,queued_id) VALUES ('tr4','st1','cron','t4',7,NULL,'skipped',NULL)",
            &[],
        );
        put(
            "INSERT INTO runs (id,thread_id,engine,state,owner_epoch,started_at,ended_at,queued_message_id) VALUES ('r1',?1,'claude','running','e','t1',NULL,'q1')",
            &[&f.thread],
        );
        put(
            "INSERT INTO runs (id,thread_id,engine,state,owner_epoch,started_at,ended_at,queued_message_id) VALUES ('r2',?1,'claude','completed','e','t1','t2','q1')",
            &[&f.thread],
        );
        put(
            "INSERT INTO queued_messages (id,thread_id,prompt,attachment_ids,created_at) VALUES ('q2',?1,'hi','[]','t2')",
            &[&f.thread],
        );

        for i in 0..10 {
            let th = format!("plan-th-{i:02}");
            let ts = format!("2026-01-01T00:00:{i:02}Z");
            put(
                "INSERT INTO threads (id,project_id,title,engine,cwd,created_at,updated_at) VALUES (?1,?2,'t','claude','/repo',?3,?3)",
                &[&th, &project, &ts],
            );
            let pl = format!(
                "{{\"steps\":[{{\"id\":\"s{i}\",\"title\":\"Step item {i}\",\"completed\":false}}]}}"
            );
            put(
                "INSERT INTO session_plan_revisions (thread_id,revision,project_id,plan_id,payload,created_at) VALUES (?1,1,?2,?3,?4,?5)",
                &[&th, &project, &format!("p{i}"), &pl, &ts],
            );
        }
        tx.commit().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    }

    s.reset_batch_query_count();
    let (edges, _) = s.crew_message_edges(c0, 50, 200).unwrap();
    let (labels, total) = s.crew_message_labels(c0, None, 50, 0).unwrap();
    let tasks = s.crew_tasks_in_crew(c0).unwrap();
    let trs = s.task_runs("st1").unwrap();
    let plan_hits = s
        .search_plan_steps(
            &project,
            &orbyn_contracts::SessionPlanStepSearch {
                query: "step".into(),
                selection: None,
            },
        )
        .unwrap();
    let q_total = s.batch_query_count();
    assert!(
        q_total <= 8,
        "expected O(1) <= 8 batch queries, got {q_total}"
    );

    assert_eq!((total, edges.len(), tasks.len()), (3, 3, 2));
    let l_m1 = labels.iter().find(|l| l.id == m1.as_str()).unwrap();
    assert_eq!(
        (
            l_m1.mode.as_deref(),
            l_m1.delivered_at.as_deref(),
            l_m1.recipients
        ),
        (Some("live"), Some("2026-01-01T00:00:03Z"), 2)
    );
    let l_m2 = labels.iter().find(|l| l.id == m2.as_str()).unwrap();
    assert_eq!(
        (
            l_m2.mode.as_deref(),
            l_m2.delivered_at.as_deref(),
            l_m2.recipients
        ),
        (None, None, 2)
    );
    let l_m0 = labels.iter().find(|l| l.id == m0.as_str()).unwrap();
    assert_eq!(
        (
            l_m0.mode.as_deref(),
            l_m0.delivered_at.as_deref(),
            l_m0.recipients
        ),
        (None, None, 0)
    );

    let outcomes: Vec<&str> = trs.iter().map(|r| r.outcome.as_str()).collect();
    assert_eq!(
        outcomes,
        vec!["completed", "queued", "cancelled", "skipped"]
    );
    assert_eq!(plan_hits.matches.len(), 10);
    assert_eq!(plan_hits.matches[0].thread_id, "plan-th-09");
}
