//! Exercise the upgrade, concurrent live writes and literal search parity.
use std::path::Path;
use std::time::{Duration, Instant};

use super::{CHUNK, pending, step};
use crate::db::{connect, migrate};
use crate::migrations::MIGRATIONS;
use crate::testing::TempDir;
use crate::{MemoryFilter, Store};

fn legacy(path: &Path, size: usize) -> rusqlite::Connection {
    let mut db = connect(path).unwrap();
    let tx = db.transaction().unwrap();
    tx.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v < 164) {
        tx.execute_batch(sql).unwrap();
        tx.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    tx.execute_batch(
        "INSERT INTO projects (id,name,path,trusted,is_git,created_at) VALUES ('p','p','/p',1,1,'now');
         INSERT INTO threads (id,project_id,title,engine,cwd,created_at,updated_at)
            VALUES ('t','p','t','claude','/p','now','now');
         INSERT INTO memories(id,title,lesson,why,scope,saved_by,status,created_at,updated_at)
            VALUES ('m','oauth_token','日本語で','100%_literal','personal','me','approved','now','now');",
    ).unwrap();
    tx.execute(
        "WITH RECURSIVE numbers(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM numbers WHERE i < ?1)
         INSERT INTO thread_messages(thread_id, run_key, message_id, seq, role, ts, text)
         SELECT 't', '', printf('%08d',i), i, 'assistant', 'now',
            CASE WHEN i=1 THEN 'oauth_token 日本語で МИР a\"b %_c'
                 ELSE printf('build output line %d: bundle complete, all tests passed', i) END FROM numbers",
        [size],
    ).unwrap();
    tx.commit().unwrap();
    db
}

fn hits(store: &Store, term: &str) -> usize {
    store
        .search_messages(term, &Default::default())
        .unwrap()
        .hits
        .len()
}

fn wait_for_index(store: &Store) {
    let start = Instant::now();
    while pending(&store.reader()).unwrap() {
        assert!(start.elapsed() < Duration::from_secs(120));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn resumes_after_interruption_and_tracks_edits_on_either_side_of_cursor() {
    let dir = TempDir::new();
    let path = dir.path().join("legacy.db");
    let mut db = legacy(&path, CHUNK * 2);
    migrate(&mut db).unwrap();
    assert!(step(&mut db).unwrap());
    db.execute_batch(
        "UPDATE thread_messages SET text='updated before cursor' WHERE seq=2;
         UPDATE thread_messages SET text='updated ahead' WHERE seq=300;
         DELETE FROM thread_messages WHERE seq=3 OR seq=301;",
    )
    .unwrap();
    drop(db);
    let store = Store::open(&path, "resume").unwrap();
    assert_eq!(hits(&store, "updated"), 2);
    wait_for_index(&store);
    for term in ["auth", "本語で", "日本", "мир", "a\"b", "%_c", "auth 日本"] {
        assert_eq!(hits(&store, term), 1, "{term}");
    }
    assert_eq!(hits(&store, "updated"), 2);
    assert_eq!(hits(&store, "auth ab"), 0);
    let count: usize = store
        .reader()
        .query_row("SELECT count(*) FROM message_fts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, CHUNK * 2 - 2);
    store
        .writer()
        .execute("DELETE FROM thread_messages WHERE seq=1", [])
        .unwrap();
    assert_eq!(hits(&store, "auth"), 0);
    assert_eq!(
        store
            .reader()
            .query_row(
                "SELECT count(*) FROM message_fts WHERE message_fts MATCH 'auth'",
                [],
                |r| r.get::<_, usize>(0)
            )
            .unwrap(),
        0
    );
}

#[test]
fn memories_rebuild_and_follow_insert_update_delete() {
    let dir = TempDir::new();
    let path = dir.path().join("memories.db");
    drop(legacy(&path, 1));
    let store = Store::open(&path, "memory").unwrap();
    let search = |term: &str| {
        store
            .list_memories(&MemoryFilter {
                q: Some(term.into()),
                ..Default::default()
            })
            .unwrap()
            .0
            .len()
    };
    for term in ["auth", "本語で", "本語", "0%_"] {
        assert_eq!(search(term), 1, "{term}");
    }
    store
        .writer()
        .execute_batch(
            "UPDATE memories SET title='changed' WHERE id='m';
         INSERT INTO memories(id,title,lesson,scope,saved_by,status,created_at,updated_at)
         VALUES ('n','oauth','other','personal','me','approved','now','now'),
                ('o','surviving','last','personal','me','approved','now','now');",
        )
        .unwrap();
    assert_eq!(search("auth"), 1);
    assert_eq!(search("changed"), 1);
    store
        .writer()
        .execute("DELETE FROM memories WHERE id='n'", [])
        .unwrap();
    assert_eq!(search("auth"), 0);
    wait_for_index(&store);
    store.repair_database().unwrap();
    assert_eq!(search("surviving"), 1);
    let snapshot = store.read.snapshot_connection().unwrap();
    for query in [
        "SELECT count(*) FROM memory_fts WHERE memory_fts MATCH 'surviving'",
        "SELECT count(*) FROM message_fts WHERE message_fts MATCH 'auth'",
    ] {
        assert_eq!(
            snapshot
                .query_row(query, [], |r| r.get::<_, usize>(0))
                .unwrap(),
            1
        );
    }
    drop(snapshot);
    store.read.release_snapshot();
    store
        .writer()
        .execute(
            "INSERT INTO memory_fts(memory_fts,rank) VALUES ('integrity-check',1)",
            [],
        )
        .unwrap();
}

#[test]
#[ignore = "manual timing on 20k and 100k messages"]
fn measure_search_and_upgrade() {
    for size in [20_000, 100_000] {
        let dir = TempDir::new();
        let path = dir.path().join("benchmark.db");
        drop(legacy(&path, size));
        let start = Instant::now();
        let store = Store::open(&path, "bench").unwrap();
        let opened = start.elapsed();
        wait_for_index(&store);
        println!(
            "{size}: upgrade/open {opened:?}, background indexing {:?}",
            start.elapsed() - opened
        );
        if size == 20_000 {
            let median = || {
                let mut samples = [Duration::ZERO; 11];
                for sample in &mut samples {
                    let start = Instant::now();
                    assert_eq!(hits(&store, "auth"), 1);
                    *sample = start.elapsed();
                }
                samples.sort();
                samples[5]
            };
            let indexed = median();
            store
                .writer()
                .execute("INSERT INTO message_search_progress VALUES ('','','')", [])
                .unwrap();
            let scan = median();
            println!(
                "20k infix median: scan {scan:?}, FTS {indexed:?}, {:.1}x",
                scan.as_secs_f64() / indexed.as_secs_f64()
            );
        }
    }
}

#[test]
fn paged_infix_matches_respect_thread_scope_and_rollback() {
    use crate::threads::search::{SearchCursor, SearchScope};

    let f = crate::tests::fixture();
    let store = &f.store;
    let scope = SearchScope {
        thread_id: Some(f.thread.clone()),
        ..Default::default()
    };
    assert!(matches!(
        store.thread_messages("missing", 1),
        Err(crate::error::CoreError::NotFound(_))
    ));
    assert!(store.thread_messages(&f.thread, 1).unwrap().is_empty());
    store
        .writer()
        .execute(
            "INSERT INTO thread_messages(thread_id,run_key,message_id,seq,role,ts,text) VALUES
           (?1,'a','m',1,'user','now','first OAUTH token'),
           (?1,'b','m',2,'assistant','now','second oauth_token'),
           (?1,'c','m',3,'user','now','<crew-chief-nudge> oauth_token')",
            [&f.thread],
        )
        .unwrap();
    {
        let mut writer = store.writer();
        let tx = writer.transaction().unwrap();
        tx.execute("UPDATE thread_messages SET text='removed'", [])
            .unwrap();
        tx.rollback().unwrap();
    }
    let mut cursor = SearchCursor::default();
    for seq in [2, 1] {
        let page = store
            .search_messages_page("token auth", &scope, &mut cursor, 1)
            .unwrap();
        assert_eq!(page.hits.len(), 1);
        assert_eq!(page.hits[0].seq, seq);
    }
    assert_eq!(
        store
            .search_messages(
                "auth",
                &SearchScope {
                    thread_id: Some("other".into()),
                    ..scope
                }
            )
            .unwrap()
            .hits
            .len(),
        0
    );
}
