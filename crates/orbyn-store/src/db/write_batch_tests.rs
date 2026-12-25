//! Parity, revision-bump, guard, and benchmark tests for batched event writes.

use std::time::Instant;

use orbyn_contracts::{AgUiEvent, RunState};

use crate::Store;
use crate::error::CoreError;
use crate::tests::{admit, fixture};

fn txt(d: &str) -> AgUiEvent {
    AgUiEvent::TextMessageContent {
        message_id: "m1".into(),
        delta: d.into(),
    }
}

#[test]
fn append_run_events_parity_guards_and_single_revision_bump() {
    let (fs, fb) = (fixture(), fixture());
    let rs = admit(&fs.store, &fs.thread).unwrap().id;
    let rb = admit(&fb.store, &fb.thread).unwrap().id;
    let mut rx = fb.store.hub().subscribe(&fb.thread);
    let mut evs = vec![AgUiEvent::TextMessageStart {
        message_id: "m1".into(),
        role: "assistant".into(),
    }];
    evs.extend((0..18).map(|i| txt(&format!("d{i} "))));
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
    let st = Store::open(&fb.path, "epoch-b").unwrap();
    assert!(matches!(
        st.append_run_events(&rb, &evs),
        Err(CoreError::StaleOwner)
    ));
    assert_eq!(fb.store.latest_seq(&fb.thread).unwrap(), seq0);
    assert_eq!(fb.store.write_revision() - b0, 1);
    fb.store.finish_run(&rb, RunState::Completed, None).unwrap();
    assert!(matches!(
        fb.store.append_run_events(&rb, &evs),
        Err(CoreError::RunClosed)
    ));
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
    let evs: Vec<_> = (0..200).map(|i| txt(&format!("t-{i} "))).collect();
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
