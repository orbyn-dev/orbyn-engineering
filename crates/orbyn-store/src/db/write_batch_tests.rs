//! Parity, atomicity, periodic pruning, revision-bump, and benchmark tests.

use std::sync::atomic::Ordering;
use std::time::Instant;

use orbyn_contracts::{AgUiEvent, RunState, ThreadUsage};
use rusqlite::params;
use serde_json::json;

use crate::error::CoreError;
use crate::runs::{UsageLedgerWrite, UsageSnapshotWrite};
use crate::tests::{admit, fixture};
use crate::threads::search::SearchScope;
use crate::{NewUsageRequest, Store};

fn req(key: &str, run: Option<&str>) -> NewUsageRequest {
    NewUsageRequest {
        request_key: key.into(),
        account: "acct".into(),
        harness: "claude".into(),
        run: run.map(Into::into),
        day: "2026-12-25".into(),
        at: "2026-12-25T01:00:00Z".into(),
        evidence: "provider_response".into(),
        total_tokens: Some(150),
        ..Default::default()
    }
}
fn tu(t: u64) -> ThreadUsage {
    ThreadUsage {
        total_tokens: Some(t),
        context_window: Some(200_000),
        raw: json!({}),
    }
}
fn sn<'a>(u: &'a ThreadUsage, ev: Option<&'a AgUiEvent>) -> UsageSnapshotWrite<'a> {
    UsageSnapshotWrite {
        thread_usage: Some(u),
        run_usage: Some(u),
        event: ev,
        clear_run_usage_if: None,
    }
}

#[test]
fn append_run_events_parity_guards_and_single_revision_bump() {
    let (fs, fb) = (fixture(), fixture());
    let rs = admit(&fs.store, &fs.thread).unwrap().id;
    let rb = admit(&fb.store, &fb.thread).unwrap().id;
    let mut rx = fb.store.hub().subscribe(&fb.thread);
    let m0 = AgUiEvent::TextMessageStart {
        message_id: "m1".into(),
        role: "assistant".into(),
    };
    let mut evs = vec![m0];
    for i in 0..18 {
        let delta = format!("d{i} ");
        evs.push(AgUiEvent::TextMessageContent {
            message_id: "m1".into(),
            delta,
        });
    }
    evs.push(AgUiEvent::TextMessageEnd {
        message_id: "m1".into(),
    });
    let (r0, b0) = (fs.store.write_revision(), fb.store.write_revision());
    let single: Vec<_> = evs
        .iter()
        .map(|e| fs.store.append_run_event(&rs, e).unwrap())
        .collect();
    let batch = fb.store.append_run_events(&rb, &evs).unwrap();
    assert_eq!(fs.store.write_revision() - r0, 20);
    assert_eq!(fb.store.write_revision() - b0, 1);
    assert_eq!(batch.len(), single.len());
    for (b, s) in batch.iter().zip(&single) {
        assert_eq!((b.seq, &b.event), (s.seq, &s.event));
    }
    assert_eq!(*rx.borrow_and_update(), batch.last().unwrap().seq);
    let sm = fs.store.thread_messages(&fs.thread, 50).unwrap();
    let bm = fb.store.thread_messages(&fb.thread, 50).unwrap();
    assert_eq!((bm.len(), &bm[0].text), (sm.len(), &sm[0].text));
    let seq0 = fb.store.latest_seq(&fb.thread).unwrap();
    assert!(fb.store.append_run_events(&rb, &[]).unwrap().is_empty());
    let es = Store::open(&fb.path, "epoch-b")
        .unwrap()
        .append_run_events(&rb, &evs);
    assert!(matches!(es, Err(CoreError::StaleOwner)));
    assert_eq!(
        (
            fb.store.latest_seq(&fb.thread).unwrap(),
            fb.store.write_revision() - b0
        ),
        (seq0, 1)
    );
    fb.store.finish_run(&rb, RunState::Completed, None).unwrap();
    assert!(matches!(
        fb.store.append_run_events(&rb, &evs),
        Err(CoreError::RunClosed)
    ));
}

#[test]
fn record_usage_and_emit_is_atomic_isolated_and_prunes_periodically() {
    let f = fixture();
    let s = &f.store;
    let run = admit(s, &f.thread).unwrap().id;
    let seq0 = s.latest_seq(&f.thread).unwrap();
    let (u, u2) = (tu(150), tu(175));
    let old = "INSERT INTO usage_requests (request_key, account, harness, at, day, evidence, created_at) VALUES (?1, 'acct', 'claude', '2026-12-10T01:00:00Z', '2026-12-10', 'provider_response', '2000-01-01T00:00:00Z')";
    let cnt = "SELECT COUNT(*) FROM usage_requests WHERE created_at = '2000-01-01T00:00:00Z'";
    let n_old = || {
        s.reader()
            .query_row(cnt, [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    s.writer().execute(old, params!["old-0"]).unwrap();
    let (req0, ev_u) = (
        req("k-0", Some(&run)),
        AgUiEvent::Custom {
            name: "usage".into(),
            value: json!(u),
        },
    );
    let (snap, empty) = (sn(&u, Some(&ev_u)), UsageSnapshotWrite::default());
    let (l0, ev0) = s
        .record_usage_and_emit(&run, Some(&req0), &snap, None, None)
        .unwrap();
    assert!(l0 == UsageLedgerWrite::Inserted && ev0.is_some());
    assert_eq!((s.latest_seq(&f.thread).unwrap(), n_old()), (seq0 + 1, 0));
    assert_eq!(s.usage(&f.thread).unwrap().unwrap().total_tokens, Some(150));
    s.writer().execute(old, params!["old-mid"]).unwrap();
    for i in 1..64 {
        assert!(
            s.record_usage_request(&req(&format!("k-{i}"), None))
                .unwrap()
        );
    }
    assert_eq!(n_old(), 1);
    assert!(s.record_usage_request(&req("k-64", None)).unwrap() && n_old() == 0);
    let rev0 = s.write_revision();
    let sk = s
        .record_usage_and_emit(&run, None, &empty, None, None)
        .unwrap();
    assert_eq!(
        (sk, s.write_revision()),
        ((UsageLedgerWrite::Skipped, None), rev0)
    );
    let dup = s
        .record_usage_and_emit(&run, Some(&req0), &snap, Some(&empty), None)
        .unwrap();
    assert_eq!(dup, (UsageLedgerWrite::Duplicate, None));
    let mut bad = req(" ", Some(&run));
    bad.account.clear();
    let (c0, sn_err) = (
        s.usage_prune_count.load(Ordering::Relaxed),
        sn(&u2, Some(&ev_u)),
    );
    let (lf, evf) = s
        .record_usage_and_emit(&run, Some(&bad), &snap, None, Some(&sn_err))
        .unwrap();
    assert!(lf == UsageLedgerWrite::Failed && evf.is_some());
    assert_eq!(s.usage(&f.thread).unwrap().unwrap().total_tokens, Some(175));
    assert_eq!(s.usage_prune_count.load(Ordering::Relaxed), c0);
    s.finish_run(&run, RunState::Completed, None).unwrap();
    let cl = req("k-closed", Some(&run));
    assert!(matches!(
        s.record_usage_and_emit(&run, Some(&cl), &snap, None, None),
        Err(CoreError::RunClosed)
    ));
    assert!(s.usage_request("k-closed").unwrap().is_none());
    s.reset_in_place(&f.path).unwrap();
    assert_eq!(s.usage_prune_count.load(Ordering::Relaxed), 0);
    s.writer().execute(old, params!["old-reset"]).unwrap();
    assert!(s.record_usage_request(&req("k-reset", None)).unwrap() && n_old() == 0);
}

#[test]
#[ignore = "wall-clock benchmark (#4799); run with --ignored"]
fn append_run_events_batch_speedup_with_normal_sync() {
    let (fs, fb) = (fixture(), fixture());
    for s in [&fs.store, &fb.store] {
        let _ = s.writer().pragma_update(None, "synchronous", "NORMAL");
    }
    let rs = admit(&fs.store, &fs.thread).unwrap().id;
    let rb = admit(&fb.store, &fb.thread).unwrap().id;
    let evs: Vec<_> = (0..200)
        .map(|i| {
            let delta = format!("t-{i} ");
            AgUiEvent::TextMessageContent {
                message_id: "m1".into(),
                delta,
            }
        })
        .collect();
    fs.store.append_run_event(&rs, &evs[0]).unwrap();
    fb.store.append_run_event(&rb, &evs[0]).unwrap();
    let t0 = Instant::now();
    for e in &evs {
        fs.store.append_run_event(&rs, e).unwrap();
    }
    let single = t0.elapsed();
    let t1 = Instant::now();
    for chunk in evs.chunks(20) {
        fb.store.append_run_events(&rb, chunk).unwrap();
    }
    let batch = t1.elapsed();
    let sp = single.as_secs_f64() / batch.as_secs_f64().max(1e-9);
    eprintln!("append_run_events: single={single:.2?} batch20={batch:.2?} speedup={sp:.2}x");
    assert!(sp >= 3.0, "expected >=3x speedup, got {sp:.2}x");
}

#[test]
fn append_run_events_coalesces_interleaved_messages_and_fts_parity() {
    let (fs, fb) = (fixture(), fixture());
    let rs = admit(&fs.store, &fs.thread).unwrap().id;
    let rb = admit(&fb.store, &fb.thread).unwrap().id;
    let st = |m: &str, r: &str| AgUiEvent::TextMessageStart {
        message_id: m.into(),
        role: r.into(),
    };
    let dl = |m: &str, d: &str| AgUiEvent::TextMessageContent {
        message_id: m.into(),
        delta: d.into(),
    };
    let b1 = [
        st("m1", "user"),
        dl("m1", "kes"),
        st("m2", "assistant"),
        dl("m1", "trel_usr_"),
        dl("m2", "kestrel_asst"),
        dl("m1", "one"),
    ];
    let b2 = [dl("m1", "_tail"), dl("m1", " done")];
    for ev in b1.iter().chain(&b2) {
        fs.store.append_run_event(&rs, ev).unwrap();
    }
    fb.store.append_run_events(&rb, &b1).unwrap();
    fb.store.append_run_events(&rb, &b2).unwrap();

    let sm = fs.store.thread_messages(&fs.thread, 50).unwrap();
    let bm = fb.store.thread_messages(&fb.thread, 50).unwrap();
    assert_eq!(bm.len(), 3);
    for (b, s) in bm[1..].iter().zip(&sm[1..]) {
        assert_eq!(
            (&b.message_id, b.seq, &b.role, &b.text),
            (&s.message_id, s.seq, &s.role, &s.text)
        );
    }
    assert_eq!(bm[1].role, "user");
    assert_eq!(bm[1].text, "kestrel_usr_one_tail done");
    let sc = SearchScope::default();
    let hit = |q| {
        fb.store.search_messages(q, &sc).unwrap().hits[0]
            .message_id
            .clone()
    };
    assert_eq!(hit("kestrel_usr_one_tail"), "m1");
    assert_eq!(hit("kestrel_asst"), "m2");
    let ic = "INSERT INTO thread_messages_fts(thread_messages_fts) VALUES ('integrity-check')";
    fb.store.writer().execute(ic, []).unwrap();
}

#[test]
fn late_harness_usage_is_billed_without_resurrecting_a_switched_meter() {
    let f = fixture();
    let s = &f.store;
    let id = &f.thread;
    let selection = orbyn_contracts::ModelSelection {
        model: Some("one:shared".into()),
        ..Default::default()
    };
    s.switch_thread_engine(id, "orbyn-harness", &selection, "")
        .unwrap();
    let run = admit(s, id).unwrap().id;
    let u = tu(150);
    let event = AgUiEvent::Custom {
        name: "usage".into(),
        value: json!(u),
    };
    let snap = sn(&u, Some(&event));
    assert!(
        s.record_usage_and_emit(&run, None, &snap, None, None)
            .unwrap()
            .1
            .is_some()
    );
    for model in ["two:shared", "one:shared"] {
        s.update_thread(
            id,
            &orbyn_contracts::UpdateThread {
                model: Some(model.into()),
                ..Default::default()
            },
            "tester",
        )
        .unwrap();
        let before = s.latest_seq(id).unwrap();
        let mut request = req(model, Some(&run));
        request.harness = "orbyn-harness".into();
        let (ledger, emitted) = s
            .record_usage_and_emit(&run, Some(&request), &snap, None, None)
            .unwrap();
        assert_eq!(ledger, UsageLedgerWrite::Inserted);
        assert!(s.usage_request(model).unwrap().is_some());
        assert!(emitted.is_none());
        assert_eq!(s.latest_seq(id).unwrap(), before);
        s.record_usage(&run, &u).unwrap();
        assert!(s.usage(id).unwrap().is_none());
        s.record_thread_usage_only(&run, &u).unwrap();
        assert!(s.usage(id).unwrap().is_none());
        assert!(
            matches!(s.latest_custom_event_row(id,"usage").unwrap().unwrap().event,AgUiEvent::Custom{value,..} if value.is_null())
        );
    }
    s.finish_run(&run, RunState::Completed, None).unwrap();
    assert_eq!(
        s.thread_cumulative_tokens(id).unwrap().tokens_total,
        Some(150)
    );
    let resumed = admit(s, id).unwrap().id;
    s.record_thread_usage_only(&resumed, &u).unwrap();
    assert_eq!(s.usage(id).unwrap(), Some(u.clone()));
    assert!(
        s.record_usage_and_emit(&resumed, None, &snap, None, None)
            .unwrap()
            .1
            .is_some()
    );
    assert_eq!(s.usage(id).unwrap(), Some(u));
}
