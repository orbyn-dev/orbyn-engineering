//! Migration 104: viewed-file marks are kept per repository, and every older mark stays on the project's own.

use rusqlite::Connection;

use crate::migrations;
use crate::testing::TempDir;
use crate::*;

#[test]
fn marks_written_before_the_migration_stay_on_the_projects_own_repository() {
    let dir = TempDir::new();
    let path = dir.path().join("old.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys=OFF;
         CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS.iter().filter(|(v, _)| *v < 104) {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1,'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO projects (id, path, name, is_git, created_at) VALUES ('proj-a', '/a', 'a', 1, 'then')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO pull_files_viewed (project_id, number, path)
         VALUES ('proj-a', 12, 'a.rs')",
        [],
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path, "epoch").unwrap();
    assert_eq!(
        store.upgrade().expect("an upgrade").to,
        migrations::MIGRATIONS.last().unwrap().0
    );
    let primary = store.viewed_files("proj-a", "proj-a", 12).unwrap();
    assert!(primary.contains("a.rs"));
    assert_eq!(primary.len(), 1);
    assert!(
        store
            .viewed_files("proj-a", "repo-b", 12)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn two_repositories_of_one_project_keep_viewed_marks_apart_for_the_same_number() {
    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("db"), "epoch").unwrap();
    let project = store
        .add_project(NewProject {
            path: "/r",
            name: "r",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();

    store
        .set_files_viewed(&project.id, &project.id, 5, &["a.rs".to_owned()], true)
        .unwrap();
    store
        .set_files_viewed(
            &project.id,
            "repo-b",
            5,
            &["a.rs".to_owned(), "b.rs".to_owned()],
            true,
        )
        .unwrap();

    assert_eq!(
        store
            .viewed_files(&project.id, &project.id, 5)
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        vec!["a.rs".to_owned()]
    );
    let second = store.viewed_files(&project.id, "repo-b", 5).unwrap();
    assert!(second.contains("a.rs") && second.contains("b.rs"));

    store
        .set_files_viewed(&project.id, "repo-b", 5, &["a.rs".to_owned()], false)
        .unwrap();
    assert_eq!(
        store
            .viewed_files(&project.id, "repo-b", 5)
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        vec!["b.rs".to_owned()]
    );
    assert!(
        store
            .viewed_files(&project.id, &project.id, 5)
            .unwrap()
            .contains("a.rs"),
        "unmarking a file in the second repository leaves the primary's mark alone"
    );
}
