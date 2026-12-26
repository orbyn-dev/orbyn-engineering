//! Exercise the redactor itself, including the first task after a full SQL batch.
use std::sync::atomic::Ordering;

use orbyn_redaction::crew_key_needles;
use orbyn_store::{SQL_IN_CHUNK, Store};
use orbyn_util::testing::TempDir;
use serde_json::{Value, json};

fn seed(store: &Store, n: usize) -> Vec<String> {
    let mut db = store.writer_for_test();
    let tx = db.transaction().unwrap();
    tx.execute(
        "WITH RECURSIVE seq(i) AS (VALUES (1) UNION ALL SELECT i+1 FROM seq WHERE i < ?1)
         INSERT INTO crew_tasks (id, crew_id, run_id, created_at, updated_at)
         SELECT 'sha256:' || i, 'crew-01', 'run-' || i, 'now', 'now' FROM seq ORDER BY i",
        [n as i64],
    )
    .unwrap();
    tx.execute(
        "INSERT INTO crew_runs (task_id, lead_thread_id, member)
         SELECT id, 'lead', 'worker' FROM crew_tasks",
        [],
    )
    .unwrap();
    let mut expected = Vec::new();
    for i in SQL_IN_CHUNK..=n {
        let task = format!("sha256:{i}");
        let mut key: Value = serde_json::from_str(include_str!(
            "../../../docs/crew/protocol/schemas/examples/answer-key.valid.basic.json"
        ))
        .unwrap();
        let run = format!("echo check-{i}");
        key["checks"][0]["params"]["run"] = json!(run);
        let id = orbyn_contracts::object_id(&key).unwrap();
        key["id"] = json!(id);
        tx.execute(
            "INSERT INTO crew_answer_keys (task_id, id, body) VALUES (?1, ?2, ?3)",
            [task.as_str(), id.as_str(), &key.to_string()],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO crew_findings (id, task_id, subject_id, lane, round, fingerprint, body)
             VALUES (?1, ?1, ?1, 'review', 1, ?1, '{}')",
            [&task],
        )
        .unwrap();
        let mut repro = key["checks"][0].clone();
        let replay = format!("echo repro-{i}");
        repro["params"]["run"] = json!(replay);
        tx.execute(
            "INSERT INTO crew_finding_repros (finding_id, subject_id, repro, created_at)
             VALUES (?1, ?1, ?2, 'now')",
            [&task, &repro.to_string()],
        )
        .unwrap();
        expected.extend([id.as_str().to_owned(), run, replay]);
    }
    tx.commit().unwrap();
    expected
}

#[test]
fn redaction_reads_keys_and_repros_in_task_order_with_a_bounded_query_count() {
    for n in [SQL_IN_CHUNK, SQL_IN_CHUNK + 1] {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("store.sqlite"), "epoch").unwrap();
        let expected = seed(&store, n);
        let calls = store.trace_reader_queries_for_test();
        assert_eq!(crew_key_needles(&store, "crew-01").unwrap(), expected);
        assert_eq!(
            calls.load(Ordering::Relaxed),
            1 + 2 * n.div_ceil(SQL_IN_CHUNK)
        );
    }
}
