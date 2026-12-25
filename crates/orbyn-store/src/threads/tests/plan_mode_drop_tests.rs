//! Migration 95: verifies the threads table no longer has a plan mode column and threads created afterward read back cleanly.

use crate::migrations;
use crate::testing::TempDir;
use crate::*;

fn thread_columns(store: &Store) -> Vec<String> {
    let reader = store.reader();
    let mut statement = reader.prepare("PRAGMA table_info(threads)").unwrap();
    statement
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<std::result::Result<_, _>>()
        .unwrap()
}

#[test]
fn migration_95_follows_94_and_drops_the_plan_mode_column_keeping_the_threads() {
    let versions: Vec<i64> = migrations::MIGRATIONS.iter().map(|(v, _)| *v).collect();
    assert!(versions.windows(2).all(|w| w[1] == w[0] + 1), "contiguous");
    assert!(versions.contains(&95));

    let dir = TempDir::new();
    let store = Store::open(&dir.path().join("orbyn.db"), "epoch-a").unwrap();
    assert!(
        !thread_columns(&store)
            .iter()
            .any(|name| name == "plan_mode"),
        "the column is gone"
    );
    let project = store
        .add_project(NewProject {
            path: "/repo",
            name: "p",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap()
        .id;
    let thread = store
        .create_thread(NewThread {
            project_id: project,
            title: "kept".into(),
            engine: "fake".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    assert_eq!(store.thread(&thread.id).unwrap().title, "kept");
}
