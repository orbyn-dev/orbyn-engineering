//! The revert record at rest: the first revert a merge records is the one kept, so a later write cannot put another commit
//! over the one on the branch, and a task this store holds no merge for records nothing.

use super::crew_escapes_tests::{open, seed};

#[test]
fn a_second_revert_write_keeps_the_commit_the_first_one_recorded() {
    let (_dir, store) = open();
    let task = seed(&store.writer(), 1, "waiting", None, "alpha", 100);
    store.set_merge_reverted(&task, "feed01").unwrap();
    let first = store.crew_merge(&task).unwrap().unwrap();
    assert_eq!(
        (
            first.review_state.as_str(),
            first.reverted_commit.as_deref()
        ),
        ("reverted", Some("feed01"))
    );
    // The branch holds the first revert. A repeated write is accepted, as the escape store's own test requires, but it must
    // not replace the commit the branch was actually reverted by.
    store.set_merge_reverted(&task, "feed02").unwrap();
    let kept = store.crew_merge(&task).unwrap().unwrap();
    assert_eq!(kept.reverted_commit.as_deref(), Some("feed01"));
    assert_eq!(kept.review_state, "reverted");
}

#[test]
fn a_task_with_no_merge_row_records_nothing() {
    let (_dir, store) = open();
    let unknown = format!("sha256:{}", "0".repeat(64));
    // A repair may name a reverting task whose merge row is gone: it writes nothing and clears nothing.
    store.set_merge_reverted(&unknown, "feed01").unwrap();
    assert!(store.crew_merge(&unknown).unwrap().is_none());
}
