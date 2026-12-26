use super::{Store, open, thread};
use crate::error::CoreError;

fn ids(store: &Store, tid: &str) -> Vec<String> {
    store
        .list_queue(tid)
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect()
}

#[test]
fn reorder_persists_and_dispatches_each_id_with_its_attachments_once() {
    let (dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    let other = thread(&store, &project, "codex", None);
    let mut expected = Vec::new();
    for n in 1..=8 {
        crate::tests::seed_attachment(&store, &tid, &format!("file-{n}"));
        let item = store
            .enqueue(
                &tid,
                &format!("item {n}"),
                &[format!("file-{n}")],
                &Default::default(),
            )
            .unwrap();
        expected.push(item.id);
        store
            .enqueue(&other, "interleaved", &[], &Default::default())
            .unwrap();
    }
    let untouched = ids(&store, &other);
    store
        .reorder_queue(&tid, &expected[7], Some(&expected[1]), &expected)
        .unwrap();
    expected[1..].rotate_right(1);
    drop(store);

    let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-b").unwrap();
    assert_eq!(ids(&store, &tid), expected);
    assert_eq!(ids(&store, &other), untouched);
    for (id, n) in expected.iter().zip([1, 8, 2, 3, 4, 5, 6, 7]) {
        let (run, sent) = store.admit_next(&tid, "system:queue").unwrap().unwrap();
        assert_eq!(&sent.id, id);
        assert_eq!(sent.prompt, format!("item {n}"));
        assert_eq!(sent.attachment_ids, [format!("file-{n}")]);
        store.mark_starting(&run.id).unwrap();
        store.mark_running(&run.id).unwrap();
        store
            .finish_run(&run.id, orbyn_contracts::RunState::Completed, None)
            .unwrap();
    }
    assert!(store.admit_next(&tid, "system:queue").unwrap().is_none());
}

#[test]
fn reorder_and_dispatch_only_allow_the_two_serial_outcomes() {
    let (_dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    for prompt in ["first", "next", "last"] {
        store
            .enqueue(&tid, prompt, &[], &Default::default())
            .unwrap();
    }
    let expected = ids(&store, &tid);
    let start = std::sync::Barrier::new(2);
    let (result, sent) = std::thread::scope(|scope| {
        let dispatch = scope.spawn(|| {
            start.wait();
            store.admit_next(&tid, "system:queue").unwrap().unwrap().1
        });
        start.wait();
        let result = store.reorder_queue(&tid, &expected[0], None, &expected);
        (result, dispatch.join().unwrap())
    });
    match result {
        Ok(rows) => {
            assert_eq!(rows[2].id, expected[0]);
            assert_eq!(sent.id, expected[1]);
            assert_eq!(
                ids(&store, &tid),
                [expected[2].clone(), expected[0].clone()]
            );
        }
        Err(CoreError::Stale(_)) => {
            assert_eq!(sent.id, expected[0]);
            assert_eq!(ids(&store, &tid), expected[1..]);
        }
        Err(err) => panic!("{err}"),
    }
    assert!(matches!(
        store.reorder_queue(&tid, &sent.id, None, &expected),
        Err(CoreError::Stale(_))
    ));
}

#[test]
fn reorder_cannot_move_or_cross_protected_rows() {
    let (_dir, store, project) = open();
    let tid = thread(&store, &project, "codex", None);
    for prompt in ["first", "next", "last"] {
        store
            .enqueue(&tid, prompt, &[], &Default::default())
            .unwrap();
    }
    let expected = ids(&store, &tid);
    for (held, crew, urgent) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        store
            .writer()
            .execute(
                "UPDATE queued_messages SET held = ?1, crew_note = ?2, urgent = ?3 WHERE id = ?4",
                rusqlite::params![held, crew, urgent, expected[0]],
            )
            .unwrap();
        for (id, before) in [
            (&expected[0], None),
            (&expected[2], Some(expected[0].as_str())),
        ] {
            assert!(matches!(
                store.reorder_queue(&tid, id, before, &expected),
                Err(CoreError::Stale(_))
            ));
        }
        assert_eq!(ids(&store, &tid), expected);
    }
}
