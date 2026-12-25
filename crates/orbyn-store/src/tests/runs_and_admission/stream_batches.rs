//! Transactional sequencing and message indexing for streaming writes.
use super::{fixture, running};
use orbyn_contracts::AgUiEvent;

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
#[ignore = "local SQLite throughput comparison"]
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
        eprintln!("3200 deltas, batched={batched}, {:?}", start.elapsed());
    }
}
