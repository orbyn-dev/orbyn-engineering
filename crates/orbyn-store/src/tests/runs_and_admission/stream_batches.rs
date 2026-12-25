//! Transactional sequencing and message indexing for streaming writes.
use super::{fixture, running};
use crate::RunUsageUpdate;
use orbyn_contracts::{AgUiEvent, ThreadUsage};
use std::borrow::Cow;

fn delta(text: &str) -> AgUiEvent {
    AgUiEvent::TextMessageContent {
        message_id: "stream-test".into(),
        delta: text.into(),
    }
}

#[test]
fn failed_batch_leaves_no_sequence_gap_index_entry_or_wake() {
    let f = fixture();
    let id = running(&f.store, &f.thread);
    let mut rx = f.store.hub().subscribe(&f.thread);
    let before = f.store.write_revision();
    let next: i64 = f
        .store
        .reader()
        .query_row(
            "SELECT next_seq FROM threads WHERE id=?1",
            [&f.thread],
            |r| r.get(0),
        )
        .unwrap();
    f.store.writer().execute_batch(&format!(
        "CREATE TEMP TRIGGER refuse_second BEFORE INSERT ON thread_events WHEN NEW.seq = {} BEGIN SELECT RAISE(ABORT,'refused'); END;",next+1
    )).unwrap();
    let batch = [delta("first"), delta(" second")];
    assert!(f.store.append_run_events(&id, &batch).is_err());
    assert!(!rx.has_changed().unwrap());
    assert!(
        f.store
            .events_after(&f.thread, next - 1, 10)
            .unwrap()
            .is_empty()
    );
    let indexed = || {
        f.store.reader().query_row(
            "SELECT text FROM thread_messages WHERE message_id='stream-test'",
            [],
            |r| r.get::<_, String>(0),
        )
    };
    assert!(matches!(
        indexed(),
        Err(rusqlite::Error::QueryReturnedNoRows)
    ));
    f.store
        .writer()
        .execute_batch("DROP TRIGGER refuse_second")
        .unwrap();
    assert!(f.store.append_run_events(&id, &[]).unwrap().is_empty());
    assert_eq!(f.store.write_revision(), before);
    let saved = f.store.append_run_events(&id, &batch).unwrap();
    assert_eq!(f.store.write_revision(), before + 1);
    assert_eq!([saved[0].seq, saved[1].seq], [next, next + 1]);
    assert_eq!(*rx.borrow_and_update(), next + 1);
    assert_eq!(indexed().unwrap(), "first second");
}

#[test]
fn compare_stream_insert_throughput() {
    let batch = vec![delta("word "); 32];
    for batched in [false, true] {
        let f = fixture();
        let id = running(&f.store, &f.thread);
        let start = std::time::Instant::now();
        for _ in 0..100 {
            if batched {
                f.store.append_run_events(&id, &batch).unwrap();
            } else {
                for event in &batch {
                    f.store.append_run_event(&id, event).unwrap();
                }
            }
        }
        let elapsed = start.elapsed();
        let messages = f.store.thread_messages(&f.thread, 10).unwrap();
        let message = messages
            .iter()
            .find(|row| row.message_id == "stream-test")
            .unwrap();
        assert_eq!(message.text, "word ".repeat(3200));
        eprintln!("3200 deltas, batched={batched}, {elapsed:?}");
    }
}

fn request(id: &str) -> crate::NewUsageRequest {
    crate::NewUsageRequest {
        request_key: "stream-row".into(),
        account: "local".into(),
        harness: "fixture".into(),
        at: "2026-12-10T01:00:00Z".into(),
        day: "2026-12-10".into(),
        evidence: "provider_response".into(),
        run: Some(id.to_owned()),
        ..Default::default()
    }
}

fn reading(total: u64, raw: serde_json::Value) -> ThreadUsage {
    ThreadUsage {
        total_tokens: Some(total),
        context_window: Some(99),
        raw,
    }
}

fn run_usage(store: &crate::Store, id: &str) -> Option<ThreadUsage> {
    let raw: Option<String> = store
        .reader()
        .query_row("SELECT usage FROM runs WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .unwrap();
    raw.map(|value| serde_json::from_str(&value).unwrap())
}

#[test]
fn usage_request_totals_and_event_share_a_commit() {
    let f = fixture();
    let id = running(&f.store, &f.thread);
    let request = request(&id);
    let gauge = reading(8, serde_json::json!({"compacted":true,"afterTokens":8}));
    let bill = reading(43, serde_json::json!({"totalTokens":43}));
    let before = f.store.write_revision();
    let record = || {
        f.store
            .record_stream_usage(&id, Some(&request), Some(&gauge), |added| {
                assert_eq!(added, Some(true));
                RunUsageUpdate::Set(Cow::Borrowed(&bill))
            })
    };
    f.store.writer().execute_batch("CREATE TEMP TRIGGER refuse_usage BEFORE INSERT ON thread_events BEGIN SELECT RAISE(ABORT,'refused'); END;").unwrap();
    assert!(record().is_err());
    assert_eq!(f.store.write_revision(), before);
    assert!(f.store.usage_request("stream-row").unwrap().is_none());
    assert!(f.store.usage(&f.thread).unwrap().is_none());
    assert_eq!(run_usage(&f.store, &id), None);
    f.store
        .writer()
        .execute_batch("DROP TRIGGER refuse_usage")
        .unwrap();
    record().unwrap();
    assert_eq!(f.store.write_revision(), before + 1);
    assert!(f.store.usage_request("stream-row").unwrap().is_some());
    assert_eq!(f.store.usage(&f.thread).unwrap().as_ref(), Some(&gauge));
    assert_eq!(run_usage(&f.store, &id), Some(bill));
    let events = f.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(
        matches!(&events.last().unwrap().event, AgUiEvent::Custom {name,value}
        if name == "usage" && *value == serde_json::json!(gauge))
    );
}

#[test]
fn billing_after_context_rolls_back_the_ledger_and_never_replaces_the_gauge() {
    let f = fixture();
    let id = running(&f.store, &f.thread);
    let request = request(&id);
    let gauge = reading(8, serde_json::json!({"used":8}));
    let bill = reading(43, serde_json::json!({"totalTokens":43}));
    f.store.record_usage(&id, &gauge).unwrap();
    let before = f.store.write_revision();
    let rx = f.store.hub().subscribe(&f.thread);
    let record = || {
        f.store
            .record_stream_usage(&id, Some(&request), None, |added| {
                assert_eq!(added, Some(true));
                RunUsageUpdate::Set(Cow::Owned(bill.clone()))
            })
    };
    f.store.writer().execute_batch("CREATE TEMP TRIGGER refuse_bill BEFORE UPDATE OF usage ON runs BEGIN SELECT RAISE(ABORT,'refused'); END;").unwrap();
    assert!(record().is_err());
    assert_eq!(f.store.write_revision(), before);
    assert!(f.store.usage_request("stream-row").unwrap().is_none());
    assert_eq!(run_usage(&f.store, &id).as_ref(), Some(&gauge));
    f.store
        .writer()
        .execute_batch("DROP TRIGGER refuse_bill")
        .unwrap();
    record().unwrap();
    assert_eq!(f.store.write_revision(), before + 1);
    assert!(f.store.usage_request("stream-row").unwrap().is_some());
    assert_eq!(f.store.usage(&f.thread).unwrap(), Some(gauge));
    assert_eq!(run_usage(&f.store, &id), Some(bill));
    assert!(!rx.has_changed().unwrap());
}

#[test]
fn replay_clears_only_provisional_context_and_preserves_the_last_bill() {
    let f = fixture();
    let id = running(&f.store, &f.thread);
    let request = request(&id);
    let gauge = reading(8, serde_json::json!({"used":8}));
    let bill = reading(43, serde_json::json!({"totalTokens":43}));
    f.store.record_usage(&id, &gauge).unwrap();
    assert!(f.store.record_usage_request(&request).unwrap());
    let replay = || {
        f.store
            .record_stream_usage(&id, Some(&request), None, |added| {
                assert_eq!(added, Some(false));
                RunUsageUpdate::ClearIf(|stored| stored.raw.get("used").is_some())
            })
            .unwrap()
    };
    let rx = f.store.hub().subscribe(&f.thread);
    let before = f.store.write_revision();
    replay();
    assert_eq!(f.store.write_revision(), before + 1);
    assert_eq!(run_usage(&f.store, &id), None);
    assert_eq!(f.store.usage(&f.thread).unwrap(), Some(gauge));
    f.store.record_run_usage_only(&id, &bill).unwrap();
    replay();
    assert_eq!(run_usage(&f.store, &id).as_ref(), Some(&bill));
    assert!(!rx.has_changed().unwrap());

    let compacted = reading(3, serde_json::json!({"compacted":true,"afterTokens":3}));
    f.store
        .record_stream_usage(&id, None, Some(&compacted), |added| {
            assert_eq!(added, None);
            RunUsageUpdate::Keep
        })
        .unwrap();
    assert!(rx.has_changed().unwrap());
    assert_eq!(f.store.usage(&f.thread).unwrap(), Some(compacted));
    assert_eq!(run_usage(&f.store, &id), Some(bill));
}
