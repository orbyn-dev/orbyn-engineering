use rusqlite::{Connection, params};

use crate::store::{migrate, migrations::MIGRATIONS};

fn at_118(conn: &Connection) {
    conn.execute_batch(
        "PRAGMA foreign_keys=ON;
         CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
    )
    .unwrap();
    for &(version, sql) in MIGRATIONS.iter().take_while(|(v, _)| *v <= 118) {
        apply(conn, version, sql);
    }
    conn.execute_batch(
        "INSERT INTO projects (id, name, path, is_git, created_at) VALUES ('p', 'Project', '/p', 1, 't');
         INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at)
         VALUES ('s', 'p', 'Existing session', 'codex', '/p', 't', 't');",
    ).unwrap();
}

fn apply(conn: &Connection, version: i64, sql: &str) {
    conn.execute_batch(sql).unwrap();
    conn.execute(
        "INSERT INTO schema_migrations VALUES (?1, ?2)",
        params![version, format!("original-{version}")],
    )
    .unwrap();
}

fn preview(conn: &Connection, latest: i64) {
    at_118(conn);
    for &(version, sql) in MIGRATIONS
        .iter()
        .filter(|(v, _)| (120..=latest + 1).contains(v))
    {
        apply(conn, version - 1, sql);
    }
    conn.execute_batch(
        r#"INSERT INTO session_plan_revisions VALUES
           ('s', 1, 'p', 'plan', '{"steps":[{"completed":true}]}', 't'),
           ('s', 2, 'p', 'plan', NULL, 'later');"#,
    )
    .unwrap();
    if latest >= 120 {
        conn.execute_batch(
            "INSERT INTO crew_tasks(id, crew_id, run_id, created_at, updated_at)
             VALUES ('sha256:task', 'c', 'r', 't', 't');
             INSERT INTO crew_plan_steps VALUES ('sha256:task', 's', 'p', 'plan', 1, 'step', 'r', 'w', 't', 'started');",
        ).unwrap();
    }
    if latest >= 121 {
        conn.execute_batch(
            "INSERT INTO session_plan_continuations VALUES ('s', 1, 'plan', 'p', 'target', 'new', 't', 1);",
        ).unwrap();
    }
}

fn number(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn check_schema(conn: &mut Connection) {
    assert!(migrate(conn).unwrap().is_none());
    assert_eq!(
        number(
            conn,
            "SELECT COUNT(*) FROM schema_migrations WHERE version BETWEEN 119 AND 123"
        ),
        5
    );
    for table in [
        "crew_goals",
        "crew_goal_candidates",
        "session_plan_revisions",
        "crew_plan_steps",
        "session_plan_continuations",
        "step_watches",
    ] {
        number(conn, &format!("SELECT COUNT(*) FROM {table}"));
    }
    assert_eq!(
        number(conn, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0
    );
}

#[test]
fn fresh_and_upstream_goals_keep_their_own_119() {
    let mut fresh = Connection::open_in_memory().unwrap();
    assert!(migrate(&mut fresh).unwrap().is_none());
    check_schema(&mut fresh);
    let mut conn = Connection::open_in_memory().unwrap();
    at_118(&conn);
    apply(&conn, 119, include_str!("../crew_goals.sql"));
    conn.execute_batch(
        r#"INSERT INTO crew_goals(id, thread_id, body) VALUES ('goal', 's', '{"id":"goal","state":"active"}');"#,
    ).unwrap();
    let upgraded = migrate(&mut conn).unwrap().unwrap();
    assert_eq!(
        (upgraded.from, upgraded.to),
        (119, MIGRATIONS.last().unwrap().0)
    );
    check_schema(&mut conn);
    assert_eq!(
        number(&conn, "SELECT COUNT(*) FROM crew_goals WHERE id='goal'"),
        1
    );
    assert_eq!(
        number(
            &conn,
            "SELECT COUNT(*) FROM schema_migrations WHERE version=119 AND applied_at='original-119'"
        ),
        1
    );
}

#[test]
fn preview_history_claims_and_revoked_links_survive_upgrade_and_reopen() {
    for latest in 119..=121 {
        let dir = crate::testing::TempDir::new();
        let path = dir.path().join("preview.db");
        let mut conn = Connection::open(&path).unwrap();
        preview(&conn, latest);
        let upgraded = migrate(&mut conn).unwrap().unwrap();
        assert_eq!(
            (upgraded.from, upgraded.to),
            (latest, MIGRATIONS.last().unwrap().0)
        );
        drop(conn);
        let mut conn = Connection::open(path).unwrap();
        check_schema(&mut conn);
        assert_eq!(
            number(
                &conn,
                "SELECT COUNT(*) FROM threads WHERE title='Existing session'"
            ),
            1
        );
        assert_eq!(
            number(
                &conn,
                "SELECT COUNT(*) FROM session_plan_revisions WHERE payload IS NULL OR json_extract(payload, '$.steps[0].completed')=1"
            ),
            2
        );
        assert_eq!(
            number(
                &conn,
                "SELECT COUNT(*) FROM crew_plan_steps WHERE started_at='started' AND claimed_run_id='r'"
            ),
            i64::from(latest >= 120)
        );
        assert_eq!(
            number(
                &conn,
                "SELECT COUNT(*) FROM session_plan_continuations WHERE revoked=1 AND target_thread_id='target'"
            ),
            i64::from(latest >= 121)
        );
        assert_eq!(
            number(
                &conn,
                "SELECT COUNT(*) FROM schema_migrations WHERE version BETWEEN 120 AND 122 AND applied_at='original-'||(version-1)"
            ),
            latest - 118
        );
    }
}

#[test]
fn inconsistent_preview_leaves_ledger_untouched() {
    for anomaly in [
        "DROP INDEX crew_plan_steps_by_source",
        "DELETE FROM schema_migrations WHERE version=120",
        "CREATE INDEX crew_goals_by_thread ON threads(id)",
    ] {
        let mut conn = Connection::open_in_memory().unwrap();
        preview(&conn, 121);
        conn.execute_batch(anomaly).unwrap();
        assert!(migrate(&mut conn).is_err());
        assert_eq!(
            number(&conn, "SELECT MAX(version) FROM schema_migrations"),
            121
        );
        assert_eq!(
            number(
                &conn,
                "SELECT COUNT(*) FROM sqlite_schema WHERE name='crew_goals'"
            ),
            0
        );
        assert_eq!(
            number(&conn, "SELECT COUNT(*) FROM session_plan_revisions"),
            2
        );
    }
}

#[test]
fn concurrent_openers_share_one_preview_upgrade() {
    let dir = crate::testing::TempDir::new();
    let path = dir.path().join("preview.db");
    preview(&Connection::open(&path).unwrap(), 120);
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let mut conn = Connection::open(&path).unwrap();
                conn.busy_timeout(std::time::Duration::from_secs(10))
                    .unwrap();
                start.wait();
                migrate(&mut conn).unwrap();
            });
        }
    });
    let mut conn = Connection::open(path).unwrap();
    check_schema(&mut conn);
    assert_eq!(number(&conn, "SELECT COUNT(*) FROM crew_plan_steps"), 1);
    assert_eq!(
        number(&conn, "SELECT COUNT(*) FROM session_plan_revisions"),
        2
    );
}

#[test]
fn preview_ddl_can_cross_checkouts_without_accepting_schema_drift() {
    for newline in ["\n", "\r\n"] {
        let mut conn = Connection::open_in_memory().unwrap();
        at_118(&conn);
        for &(version, sql) in MIGRATIONS.iter().filter(|(v, _)| (120..=122).contains(v)) {
            let ddl = sql.replace("\r\n", "\n").replace('\n', newline);
            apply(&conn, version - 1, &ddl);
        }
        assert_eq!(migrate(&mut conn).unwrap().unwrap().from, 121);
        check_schema(&mut conn);
    }
    let mut conn = Connection::open_in_memory().unwrap();
    at_118(&conn);
    let drift =
        include_str!("../session_plan_revisions.sql").replace("payload TEXT", "payload BLOB");
    apply(&conn, 119, &drift);
    assert!(migrate(&mut conn).is_err());
    assert_eq!(
        number(&conn, "SELECT MAX(version) FROM schema_migrations"),
        119
    );
}

#[test]
fn a_failure_after_renumbering_rolls_back_goals_and_restores_the_preview_ledger() {
    let mut conn = Connection::open_in_memory().unwrap();
    preview(&conn, 121);
    // Fire only after the preview rows have actually shifted and the new
    // goals tables exist, rather than failing the schema preflight.
    conn.execute_batch(
        "CREATE TRIGGER fail_goal_record BEFORE INSERT ON schema_migrations
         WHEN NEW.version=119 AND EXISTS(
             SELECT 1 FROM schema_migrations WHERE version=122 AND applied_at='original-121')
         BEGIN SELECT RAISE(ABORT, 'injected failure after renumbering'); END;",
    )
    .unwrap();
    let error = migrate(&mut conn).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("injected failure after renumbering")
    );
    assert_eq!(
        number(
            &conn,
            "SELECT COUNT(*) FROM schema_migrations
        WHERE version>=119 AND applied_at='original-'||version"
        ),
        3
    );
    assert_eq!(
        number(&conn, "SELECT MAX(version) FROM schema_migrations"),
        121
    );
    assert_eq!(
        number(
            &conn,
            "SELECT COUNT(*) FROM sqlite_schema WHERE name IN
        ('crew_goals','crew_goal_candidates')"
        ),
        0
    );
    assert_eq!(
        number(
            &conn,
            "SELECT COUNT(*) FROM crew_plan_steps WHERE claimed_run_id='r'"
        ),
        1
    );
    assert_eq!(
        number(
            &conn,
            "SELECT COUNT(*) FROM session_plan_continuations WHERE revoked=1"
        ),
        1
    );
    conn.execute_batch("DROP TRIGGER fail_goal_record").unwrap();
    assert_eq!(migrate(&mut conn).unwrap().unwrap().from, 121);
    check_schema(&mut conn);
}

#[test]
fn a_failure_recording_122_rolls_back_the_whole_window_and_retries_after_reopen() {
    for initial in [118, 119] {
        let dir = crate::testing::TempDir::new();
        let path = dir.path().join("late.db");
        let mut conn = Connection::open(&path).unwrap();
        if initial == 118 {
            at_118(&conn);
        } else {
            preview(&conn, initial);
        }
        conn.execute_batch(
            "CREATE TRIGGER fail_last_record BEFORE INSERT ON schema_migrations
             WHEN NEW.version=122
             BEGIN SELECT RAISE(ABORT, 'injected failure at 122'); END;",
        )
        .unwrap();
        let error = migrate(&mut conn).unwrap_err();
        assert!(error.to_string().contains("injected failure at 122"));
        drop(conn);
        let mut conn = Connection::open(&path).unwrap();
        assert_eq!(
            number(&conn, "SELECT MAX(version) FROM schema_migrations"),
            initial
        );
        assert_eq!(
            number(
                &conn,
                "SELECT COUNT(*) FROM schema_migrations
            WHERE version>=119 AND applied_at='original-'||version"
            ),
            initial - 118
        );
        assert_eq!(
            number(
                &conn,
                "SELECT COUNT(*) FROM sqlite_schema WHERE name IN
            ('crew_goals','crew_goal_candidates','crew_plan_steps','session_plan_continuations')"
            ),
            0
        );
        assert_eq!(
            number(
                &conn,
                "SELECT COUNT(*) FROM sqlite_schema WHERE name='session_plan_revisions'"
            ),
            initial - 118
        );
        conn.execute_batch("DROP TRIGGER fail_last_record").unwrap();
        let upgrade = migrate(&mut conn).unwrap().unwrap();
        assert_eq!(
            (upgrade.from, upgrade.to),
            (initial, MIGRATIONS.last().unwrap().0)
        );
        check_schema(&mut conn);
        assert_eq!(
            number(&conn, "SELECT COUNT(*) FROM session_plan_revisions"),
            (initial - 118) * 2
        );
    }
}

fn watch_preview(conn: &Connection) {
    preview(conn, 120);
    apply(conn, 121, include_str!("../step_watches.sql"));
    conn.execute_batch(
        r#"INSERT INTO step_watches VALUES
            ('w', 's', 'p', 'secondary', 37, 'github.com/example/repo', 1, 8, 2,
             '{"state":"failed"}', '{"state":"pending"}', 1);"#,
    )
    .unwrap();
}

fn check_watch(conn: &Connection) {
    assert_eq!(
        number(
            conn,
            r#"SELECT COUNT(*) FROM step_watches
               WHERE id='w' AND thread_id='s' AND project_id='p' AND repo_id='secondary'
               AND number=37 AND origin='github.com/example/repo' AND active=1
               AND generation=8 AND failures=2 AND pending=1
               AND snapshot='{"state":"failed"}' AND delivered='{"state":"pending"}'"#
        ),
        1
    );
}

#[test]
fn watch_preview_preserves_pending_delivery_and_claims_across_rollback_and_reopen() {
    let dir = crate::testing::TempDir::new();
    let path = dir.path().join("watch.db");
    let mut conn = Connection::open(&path).unwrap();
    watch_preview(&conn);
    conn.execute_batch(
        "CREATE TRIGGER fail_links BEFORE INSERT ON schema_migrations
         WHEN NEW.version=122 AND EXISTS (
             SELECT 1 FROM schema_migrations WHERE version=123 AND applied_at='original-121')
         BEGIN SELECT RAISE(ABORT, 'after watch remap'); END;",
    )
    .unwrap();
    let error = migrate(&mut conn).unwrap_err();
    assert!(error.to_string().contains("after watch remap"));
    drop(conn);
    let mut conn = Connection::open(&path).unwrap();
    assert_eq!(
        number(
            &conn,
            "SELECT COUNT(*) FROM schema_migrations WHERE version>=119 AND applied_at='original-'||version"
        ),
        3
    );
    assert_eq!(
        number(
            &conn,
            "SELECT COUNT(*) FROM sqlite_schema WHERE name IN
             ('crew_goals','crew_goal_candidates','session_plan_continuations')"
        ),
        0
    );
    check_watch(&conn);
    conn.execute_batch("DROP TRIGGER fail_links").unwrap();
    let upgrade = migrate(&mut conn).unwrap().unwrap();
    assert_eq!(
        (upgrade.from, upgrade.to),
        (121, MIGRATIONS.last().unwrap().0)
    );
    drop(conn);
    let mut conn = Connection::open(&path).unwrap();
    check_schema(&mut conn);
    check_watch(&conn);
    assert_eq!(
        number(
            &conn,
            "SELECT COUNT(*) FROM schema_migrations WHERE
             (version, applied_at) IN ((120,'original-119'),(121,'original-120'),(123,'original-121'))"
        ),
        3
    );
    assert_eq!(
        number(&conn, "SELECT COUNT(*) FROM session_plan_revisions"),
        2
    );
    assert_eq!(
        number(
            &conn,
            "SELECT COUNT(*) FROM crew_plan_steps WHERE claimed_run_id='r'"
        ),
        1
    );
}

#[test]
fn mixed_or_modified_watch_preview_is_rejected_before_remapping() {
    for drift in [
        include_str!("../session_plan_continuations.sql"),
        "ALTER TABLE step_watches ADD COLUMN extra TEXT",
        "DROP INDEX step_watch_project",
        "DROP INDEX step_watch_owner;
         CREATE INDEX step_watch_owner ON step_watches(thread_id,repo_id,number) WHERE active",
        "DROP INDEX step_watch_pending;
         CREATE INDEX step_watch_pending ON step_watches(pending)",
    ] {
        let mut conn = Connection::open_in_memory().unwrap();
        watch_preview(&conn);
        conn.execute_batch(drift).unwrap();
        let error = migrate(&mut conn).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Unrecognized session plan migration history")
        );
        assert_eq!(
            number(
                &conn,
                "SELECT COUNT(*) FROM schema_migrations WHERE version>=119 AND applied_at='original-'||version"
            ),
            3
        );
        check_watch(&conn);
    }
}

#[test]
fn canonical_plan_releases_keep_their_ledger_when_watches_are_added() {
    for latest in 120..=122 {
        let mut conn = Connection::open_in_memory().unwrap();
        at_118(&conn);
        for &(version, sql) in MIGRATIONS
            .iter()
            .filter(|(v, _)| (119..=latest).contains(v))
        {
            apply(&conn, version, sql);
        }
        assert_eq!(migrate(&mut conn).unwrap().unwrap().from, latest);
        check_schema(&mut conn);
        assert_eq!(
            number(
                &conn,
                "SELECT COUNT(*) FROM schema_migrations WHERE version>=119 AND applied_at='original-'||version"
            ),
            latest - 118
        );
    }
}
