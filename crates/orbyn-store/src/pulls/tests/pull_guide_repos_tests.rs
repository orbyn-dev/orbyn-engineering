//! Migration 102: a review guide is kept per repository, and every older guide stays on the project's own.

use rusqlite::Connection;

use crate::migrations;
use crate::testing::TempDir;
use crate::*;

fn write(store: &Store, thread: &str, project: &str, repo: &str, number: u64, title: &str) {
    let stops = format!(r#"[{{"title":"{title}","summary":"","files":[],"questions":[]}}]"#);
    store
        .write_pull_guide(
            project,
            repo,
            number,
            &PullGuideWrite {
                head_sha: None,
                stops: &stops,
                thread_id: Some(thread),
            },
        )
        .unwrap();
}

fn title(store: &Store, project: &str, repo: &str, number: u64) -> Option<String> {
    store
        .pull_guide(project, repo, number)
        .unwrap()
        .map(|guide| guide.stops[0].title.clone())
}

#[test]
fn guides_written_before_the_migration_stay_on_the_projects_own_repository() {
    let dir = TempDir::new();
    let path = dir.path().join("old.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys=OFF;
         CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS.iter().filter(|(v, _)| *v < 102) {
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
        "INSERT INTO pull_guides (project_id, number, head_sha, stops, thread_id, written_at)
         VALUES ('proj-a', 12, 'abc', '[{\"title\":\"Old\",\"summary\":\"\",\"files\":[],\"questions\":[]}]', NULL, 'then')",
        [],
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path, "epoch").unwrap();
    assert_eq!(
        store.upgrade().expect("an upgrade").to,
        migrations::MIGRATIONS.last().unwrap().0
    );
    assert_eq!(
        title(&store, "proj-a", "proj-a", 12).as_deref(),
        Some("Old")
    );
    assert_eq!(title(&store, "proj-a", "repo-b", 12), None);
}

#[test]
fn two_repositories_of_one_project_keep_a_guide_each_for_the_same_number() {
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
    let thread = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "t".into(),
            engine: "fake".into(),
            model: None,
            cwd: "/r".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;
    write(&store, &thread, &project.id, &project.id, 5, "Primary");
    write(&store, &thread, &project.id, "repo-b", 5, "Second");
    assert_eq!(
        title(&store, &project.id, &project.id, 5).as_deref(),
        Some("Primary")
    );
    assert_eq!(
        title(&store, &project.id, "repo-b", 5).as_deref(),
        Some("Second")
    );
    write(&store, &thread, &project.id, "repo-b", 5, "Second again");
    assert_eq!(
        title(&store, &project.id, "repo-b", 5).as_deref(),
        Some("Second again")
    );
    assert_eq!(
        title(&store, &project.id, &project.id, 5).as_deref(),
        Some("Primary")
    );
    // The writer's own link names the repository its number is read in.
    store.link_pull(&thread, "repo-b", &pull(5)).unwrap();
    assert_eq!(
        store.linked_pull_repo(&thread, &project.id, 5).unwrap(),
        "repo-b"
    );
    store.link_pull(&thread, &project.id, &pull(5)).unwrap();
    assert_eq!(
        store.linked_pull_repo(&thread, &project.id, 5).unwrap(),
        project.id,
        "the project's own repository wins when both have the number"
    );
    assert_eq!(
        store.linked_pull_repo(&thread, &project.id, 9).unwrap(),
        project.id
    );
}

fn pull(number: u64) -> orbyn_contracts::PullRequest {
    orbyn_contracts::PullRequest {
        number,
        title: "t".into(),
        url: "u".into(),
        state: "open".into(),
        head: "h".into(),
        base: "b".into(),
        author: None,
        draft: false,
        updated_at: None,
        merged_at: None,
        labels: Vec::new(),
        review_state: None,
        checks_state: None,
        checks: None,
    }
}
