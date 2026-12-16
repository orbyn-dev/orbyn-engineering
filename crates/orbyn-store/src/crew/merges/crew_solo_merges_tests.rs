//! Recorded local non-crew merges at rest (migration 104, issue #2744).

use rusqlite::Connection;

use super::*;
use crate::crew::test_fixtures::merge_record;
use crate::testing::TempDir;

fn open() -> (TempDir, Store) {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.db"), "epoch-a").unwrap();
    (dir, store)
}

fn project(store: &Store, path: &str) -> String {
    store
        .add_project(NewProject {
            path,
            name: "p",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap()
        .id
}

fn commit_id(n: u8) -> String {
    format!("{n:02x}").repeat(20)
}

fn solo(project_id: &str, commit_id: String, merged_unix: i64) -> NewSoloMerge {
    NewSoloMerge {
        project_id: project_id.to_owned(),
        commit_id,
        thread_id: None,
        engine: Some("claude".to_owned()),
        areas: vec!["docs/guides".to_owned()],
        reverted: false,
        reworked: false,
        duration_secs: Some(600),
        tokens: Some(12_000),
        source: "local_git".to_owned(),
        merged_unix,
    }
}

#[test]
fn migration_108_follows_107_and_creates_crew_solo_merges() {
    let versions: Vec<i64> = migrations::MIGRATIONS.iter().map(|(v, _)| *v).collect();
    assert!(versions.windows(2).all(|w| w[1] == w[0] + 1), "contiguous");
    assert!(versions.contains(&108));

    let dir = TempDir::new();
    let path = dir.path().join("old.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys=ON; CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS.iter().filter(|(v, _)| *v <= 107) {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1,'fixture')",
            [version],
        )
        .unwrap();
    }
    drop(conn);

    let store = Store::open(&path, "upgrade").unwrap();
    let upgrade = store.upgrade().expect("108 applies on 107 database");
    assert_eq!(upgrade.from, 107);
    assert!(upgrade.to >= 108);
}

#[test]
fn solo_merges_round_trip_dedupe_audit_and_reject_crew_merges() {
    let (_dir, store) = open();
    let p1 = project(&store, "/repo-1");
    let p2 = project(&store, "/repo-2");
    let c1 = commit_id(1);
    let c2 = commit_id(2);

    assert!(
        store
            .record_solo_merge(&solo(&p1, c1.clone(), 100))
            .unwrap()
    );
    assert!(
        !store
            .record_solo_merge(&solo(&p1, c1.clone(), 200))
            .unwrap(),
        "duplicate commit is ignored"
    );
    assert!(
        store
            .record_solo_merge(&solo(&p2, c2.clone(), 300))
            .unwrap()
    );

    let p1_rows = store.solo_merges_of_project_since(&p1, 50).unwrap();
    assert_eq!(p1_rows.len(), 1);
    assert_eq!(p1_rows[0].commit_id, c1);
    assert_eq!(p1_rows[0].merged_unix, 100);
    assert_eq!(p1_rows[0].areas, vec!["docs/guides".to_owned()]);
    assert_eq!(p1_rows[0].duration_secs, Some(600));
    assert_eq!(p1_rows[0].tokens, Some(12_000));
    assert!(
        store
            .solo_merges_of_project_since(&p1, 101)
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.solo_merges_since(50).unwrap().len(), 2);

    let audits: Vec<_> = store
        .list_audit(None, 100)
        .unwrap()
        .into_iter()
        .filter(|event| event.action == "crew.solo_merge")
        .collect();
    assert_eq!(audits.len(), 2, "duplicate insert writes no second audit");

    assert!(
        store
            .mark_solo_merge_outcome(&p1, &c1, true, false)
            .unwrap()
    );
    assert!(
        !store
            .mark_solo_merge_outcome(&p1, &c1, false, false)
            .unwrap()
    );
    let updated = store.solo_merges_of_project_since(&p1, 50).unwrap();
    assert!(updated[0].reverted);
    assert!(!updated[0].reworked);

    // Invalid commit id and unknown source are refused.
    assert!(
        store
            .record_solo_merge(&solo(&p1, "short".into(), 100))
            .is_err()
    );
    let mut bad_source = solo(&p1, commit_id(3), 100);
    bad_source.source = "guessed".to_owned();
    assert!(store.record_solo_merge(&bad_source).is_err());

    // A commit that belongs to `crew_merges` for the same project cannot be recorded as solo.
    let task_id = format!("sha256:{:064x}", 99u32);
    let lead = store
        .create_thread(NewThread {
            project_id: p1.clone(),
            title: "lead".into(),
            engine: "fake".into(),
            model: None,
            cwd: "/repo-1".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    store
        .writer()
        .execute(
            "INSERT INTO crew_tasks (id, crew_id, run_id, created_at, updated_at) VALUES (?1, 'crew-1', 'run-99', 't', 't')",
            rusqlite::params![task_id],
        )
        .unwrap();
    store.add_crew_run(&task_id, &lead, "worker-1").unwrap();
    let mut m = merge_record(&task_id, "/repo-1", "main", "crew merge");
    m.merge_commit = commit_id(44);
    m.candidate = commit_id(45);
    store.add_crew_merge(&m).unwrap();
    assert!(
        store
            .record_solo_merge(&solo(&p1, commit_id(44), 500))
            .is_err()
    );
    assert!(
        store
            .record_solo_merge(&solo(&p1, commit_id(45), 500))
            .is_err()
    );
}
