use rusqlite::{Connection, params};

use crate::store::{migrate, migrations::MIGRATIONS, store_sql as sql};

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

const PLAN_SQL: [&str; 3] = [
    sql!("threads/session_plan_revisions.sql"),
    sql!("crew_planning/crew_plan_steps.sql"),
    sql!("threads/session_plan_continuations.sql"),
];

// Fixtures use the historical SQL directly, independent of the current ledger order.
fn shipped(conn: &Connection, latest: i64) {
    at_118(conn);
    if latest >= 119 {
        apply(conn, 119, sql!("crew_planning/crew_goals.sql"));
        conn.execute_batch(
            r#"INSERT INTO crew_goals(id, thread_id, body) VALUES ('goal', 's', '{"id":"goal","state":"active"}');"#,
        ).unwrap();
    }
    if latest >= 120 {
        apply(conn, 120, sql!("crew_planning/crew_futures.sql"));
        conn.execute_batch(
            r#"INSERT INTO crew_futures_settings VALUES ('p', 1);
               INSERT INTO crew_futures_experiments VALUES ('exp', 'p', '{"id":"exp","sample":42}');"#,
        ).unwrap();
    }
    if latest >= 121 {
        apply(conn, 121, sql!("threads/thread_parent_run.sql"));
        conn.execute_batch(
            "INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at,
                                  parent_thread_id, relation, parent_run_id)
             VALUES ('child', 'p', 'Worker', 'codex', '/p', 't', 't', 's', 'subagent', 'run-1');",
        )
        .unwrap();
    }
    if latest >= 122 {
        apply(conn, 122, sql!("crew_planning/crew_decisions.sql"));
        conn.execute_batch(
            "INSERT INTO crew_decisions
             (id, project_id, domain, setting_key, title, current_version_id, created_at, updated_at)
             VALUES ('dec-1', 'p', 'architecture', NULL, 'Use SQLite', NULL, 't', 't');",
        )
        .unwrap();
    }
}

fn preview(conn: &Connection, first: i64, latest: i64) {
    shipped(conn, first - 1);
    for (version, sql) in (first..=latest).zip(PLAN_SQL) {
        apply(conn, version, sql);
    }
    conn.execute_batch(
        r#"INSERT INTO session_plan_revisions VALUES
           ('s', 1, 'p', 'plan', '{"steps":[{"completed":true}]}', 't'),
           ('s', 2, 'p', 'plan', NULL, 'later');"#,
    )
    .unwrap();
    if latest > first {
        conn.execute_batch(
            "INSERT INTO crew_tasks(id, crew_id, run_id, created_at, updated_at)
             VALUES ('sha256:task', 'c', 'r', 't', 't');
             INSERT INTO crew_plan_steps VALUES ('sha256:task', 's', 'p', 'plan', 1, 'step', 'r', 'w', 't', 'started');",
        ).unwrap();
    }
    if latest >= first + 2 {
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
            "SELECT COUNT(*) FROM schema_migrations WHERE version BETWEEN 119 AND 126"
        ),
        8
    );
    assert_eq!(
        number(conn, "SELECT COUNT(*) FROM pragma_table_xinfo('threads')
        WHERE name='parent_run_id' AND type='TEXT' AND [notnull]=0 AND dflt_value IS NULL AND hidden=0"),
        1
    );
    assert_eq!(
        number(
            conn,
            "SELECT COUNT(*) FROM pragma_index_info('threads_by_parent_run')
        WHERE (seqno=0 AND name='parent_thread_id') OR (seqno=1 AND name='parent_run_id')"
        ),
        2
    );
    for table in [
        "crew_goals",
        "crew_goal_candidates",
        "crew_futures_settings",
        "crew_futures_experiments",
        "crew_decisions",
        "crew_decision_versions",
        "crew_decision_scopes",
        "crew_decision_evidence",
        "crew_run_skill_ledger",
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

fn check_shipped(conn: &Connection, latest: i64) {
    assert_eq!(
        number(
            conn,
            "SELECT COUNT(*) FROM schema_migrations
        WHERE version BETWEEN 119 AND 122 AND applied_at='original-'||version"
        ),
        latest - 118
    );
    assert_eq!(
        number(
            conn,
            "SELECT COUNT(*) FROM crew_goals
        WHERE id='goal' AND thread_id='s' AND json_extract(body,'$.state')='active'"
        ),
        i64::from(latest >= 119)
    );
    assert_eq!(
        number(
            conn,
            "SELECT COUNT(*) FROM threads WHERE id='child' AND parent_thread_id='s'
             AND parent_run_id='run-1' AND relation='subagent'"
        ),
        i64::from(latest >= 121)
    );
    assert_eq!(
        number(
            conn,
            "SELECT COUNT(*) FROM threads WHERE id='s' AND parent_run_id IS NULL"
        ),
        1
    );
    for sql in [
        "SELECT COUNT(*) FROM crew_futures_settings WHERE project_id='p' AND enabled=1",
        "SELECT COUNT(*) FROM crew_futures_experiments WHERE id='exp' AND project_id='p' AND json_extract(record,'$.sample')=42",
    ] {
        assert_eq!(number(conn, sql), i64::from(latest >= 120));
    }
    assert_eq!(
        number(
            conn,
            "SELECT COUNT(*) FROM crew_decisions
             WHERE id='dec-1' AND project_id='p' AND domain='architecture' AND title='Use SQLite'"
        ),
        i64::from(latest >= 122)
    );
}

fn check_preview(conn: &Connection, first: i64, latest: i64) {
    check_shipped(conn, first - 1);
    assert_eq!(
        number(
            conn,
            "SELECT COUNT(*) FROM threads WHERE id='s' AND title='Existing session'"
        ),
        1
    );
    assert_eq!(
        number(
            conn,
            "SELECT COUNT(*) FROM session_plan_revisions
        WHERE thread_id='s' AND project_id='p' AND plan_id='plan' AND
        ((revision=1 AND created_at='t' AND json_extract(payload, '$.steps[0].completed')=1)
        OR (revision=2 AND created_at='later' AND payload IS NULL))"
        ),
        2
    );
    assert_eq!(
        number(
            conn,
            "SELECT COUNT(*) FROM crew_plan_steps
        WHERE task_id='sha256:task' AND source_thread_id='s' AND plan_id='plan' AND revision=1
        AND step_id='step' AND worker_thread_id='w' AND claimed_run_id='r'
        AND claimed_at='t' AND started_at='started'"
        ),
        i64::from(latest > first)
    );
    assert_eq!(
        number(
            conn,
            "SELECT COUNT(*) FROM session_plan_continuations
        WHERE source_thread_id='s' AND source_revision=1 AND source_plan_id='plan'
        AND target_thread_id='target' AND target_plan_id='new' AND revoked=1"
        ),
        i64::from(latest >= first + 2)
    );
    for version in first..=latest {
        let timestamp: String = conn
            .query_row(
                "SELECT applied_at FROM schema_migrations WHERE version=?1",
                [version + (123 - first)],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(timestamp, format!("original-{version}"));
    }
}

fn snapshot(conn: &Connection) -> Vec<(String, String)> {
    conn.prepare(
        "SELECT CAST(version AS TEXT), applied_at FROM schema_migrations
        UNION ALL SELECT name, COALESCE(sql,'') FROM sqlite_schema ORDER BY 1,2",
    )
    .unwrap()
    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
    .unwrap()
    .collect::<rusqlite::Result<_>>()
    .unwrap()
}

#[test]
fn fresh_and_shipped_goals_futures_parent_runs_and_decisions_keep_their_own_versions() {
    let mut fresh = Connection::open_in_memory().unwrap();
    assert!(migrate(&mut fresh).unwrap().is_none());
    check_schema(&mut fresh);
    for latest in [119, 120, 121, 122] {
        let mut conn = Connection::open_in_memory().unwrap();
        shipped(&conn, latest);
        let upgraded = migrate(&mut conn).unwrap().unwrap();
        assert_eq!(
            (upgraded.from, upgraded.to),
            (latest, MIGRATIONS.last().unwrap().0)
        );
        check_schema(&mut conn);
        check_shipped(&conn, latest);
    }
}

#[test]
fn preview_history_claims_and_revoked_links_survive_upgrade_and_reopen() {
    for first in 119..=123 {
        for latest in first..=first + 2 {
            let dir = crate::testing::TempDir::new();
            let path = dir.path().join("preview.db");
            let mut conn = Connection::open(&path).unwrap();
            preview(&conn, first, latest);
            let end = MIGRATIONS.last().unwrap().0;
            let upgrade = migrate(&mut conn).unwrap().map(|u| (u.from, u.to));
            assert_eq!(upgrade, (latest < end).then_some((latest, end)));
            drop(conn);
            let mut conn = Connection::open(path).unwrap();
            check_schema(&mut conn);
            check_preview(&conn, first, latest);
        }
    }
}

#[test]
fn inconsistent_preview_leaves_ledger_untouched() {
    for first in 119..=123 {
        for anomaly in [
            "DROP INDEX crew_plan_steps_by_source",
            "DELETE FROM schema_migrations WHERE version=120",
            "ALTER TABLE session_plan_revisions ADD COLUMN unknown_version TEXT",
            match first {
                119 => "CREATE INDEX crew_goals_by_thread ON threads(id)",
                120 => "CREATE TABLE crew_futures_settings(project_id TEXT)",
                121 => "DROP INDEX crew_futures_by_project",
                122 => "DROP INDEX threads_by_parent_run",
                _ => "DROP INDEX crew_decisions_by_project",
            },
        ] {
            let mut conn = Connection::open_in_memory().unwrap();
            preview(&conn, first, first + 2);
            conn.execute_batch(anomaly).unwrap();
            let before = snapshot(&conn);
            assert!(migrate(&mut conn).is_err(), "first={first}: {anomaly}");
            assert_eq!(snapshot(&conn), before);
            assert_eq!(
                number(&conn, "SELECT COUNT(*) FROM session_plan_revisions"),
                2
            );
        }
    }
}

#[test]
fn concurrent_openers_share_one_preview_upgrade() {
    for (first, latest) in [(119, 120), (120, 122), (121, 123), (122, 124)] {
        concurrent_upgrade(first, latest);
    }
}

fn concurrent_upgrade(first: i64, latest: i64) {
    let dir = crate::testing::TempDir::new();
    let path = dir.path().join("preview.db");
    preview(&Connection::open(&path).unwrap(), first, latest);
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
    check_preview(&conn, first, latest);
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
        for (version, sql) in (119..=121).zip(PLAN_SQL) {
            let ddl = sql.replace("\r\n", "\n").replace('\n', newline);
            apply(&conn, version, &ddl);
        }
        assert_eq!(migrate(&mut conn).unwrap().unwrap().from, 121);
        check_schema(&mut conn);
    }
    let mut conn = Connection::open_in_memory().unwrap();
    at_118(&conn);
    let drift = sql!("threads/session_plan_revisions.sql").replace("payload TEXT", "payload BLOB");
    apply(&conn, 119, &drift);
    assert!(migrate(&mut conn).is_err());
    assert_eq!(
        number(&conn, "SELECT MAX(version) FROM schema_migrations"),
        119
    );
}

#[test]
fn a_failure_after_renumbering_restores_each_preview_ledger() {
    for first in [119, 120, 121, 122] {
        let mut conn = Connection::open_in_memory().unwrap();
        let latest = first + 2;
        preview(&conn, first, latest);
        // Fire only after the last preview row moved and the missing tables were created.
        conn.execute_batch(&format!(
            "CREATE TRIGGER fail_record BEFORE INSERT ON schema_migrations
             WHEN NEW.version={first} AND EXISTS(
             SELECT 1 FROM schema_migrations WHERE version=125 AND applied_at='original-{latest}')
             BEGIN SELECT RAISE(ABORT, 'injected failure after renumbering'); END;"
        ))
        .unwrap();
        let before = snapshot(&conn);
        let error = migrate(&mut conn).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("injected failure after renumbering")
        );
        assert_eq!(snapshot(&conn), before);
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
        conn.execute_batch("DROP TRIGGER fail_record").unwrap();
        assert_eq!(migrate(&mut conn).unwrap().unwrap().from, latest);
        check_schema(&mut conn);
        check_preview(&conn, first, latest);
    }
}

#[test]
fn a_failure_recording_126_rolls_back_the_whole_window_and_retries_after_reopen() {
    for (first, initial) in [
        (119, 118),
        (119, 119),
        (120, 121),
        (121, 120),
        (121, 122),
        (122, 121),
        (122, 123),
        (123, 122),
        (123, 124),
        (123, 125),
    ] {
        let dir = crate::testing::TempDir::new();
        let path = dir.path().join("late.db");
        let mut conn = Connection::open(&path).unwrap();
        if initial < first {
            shipped(&conn, initial);
        } else {
            preview(&conn, first, initial);
        }
        conn.execute_batch(
            "CREATE TRIGGER fail_last_record BEFORE INSERT ON schema_migrations
             WHEN NEW.version=126
             BEGIN SELECT RAISE(ABORT, 'injected failure at 126'); END;",
        )
        .unwrap();
        let before = snapshot(&conn);
        let error = migrate(&mut conn).unwrap_err();
        assert!(error.to_string().contains("injected failure at 126"));
        drop(conn);
        let mut conn = Connection::open(&path).unwrap();
        assert_eq!(snapshot(&conn), before);
        conn.execute_batch("DROP TRIGGER fail_last_record").unwrap();
        let upgrade = migrate(&mut conn).unwrap().unwrap();
        assert_eq!(
            (upgrade.from, upgrade.to),
            (initial, MIGRATIONS.last().unwrap().0)
        );
        check_schema(&mut conn);
        if initial < first {
            check_shipped(&conn, initial);
            assert_eq!(
                number(&conn, "SELECT COUNT(*) FROM session_plan_revisions"),
                0
            );
        } else {
            check_preview(&conn, first, initial);
        }
    }
}

#[test]
fn complete_objects_in_an_unrecognized_order_do_not_claim_preview_versions() {
    for ddl in [
        sql!("crew_planning/crew_futures.sql"),
        sql!("threads/thread_parent_run.sql"),
        sql!("crew_planning/crew_decisions.sql"),
        PLAN_SQL[1],
        PLAN_SQL[2],
        sql!("threads/step_watches.sql"),
    ] {
        let mut conn = Connection::open_in_memory().unwrap();
        at_118(&conn);
        apply(&conn, 119, ddl);
        let before = snapshot(&conn);
        assert!(migrate(&mut conn).is_err());
        assert_eq!(snapshot(&conn), before);
    }
}

#[test]
fn later_versions_may_extend_the_schema_but_never_authorize_shifting_a_partial_ledger() {
    for missing in std::iter::once(None).chain((119..=126).map(Some)) {
        let mut conn = Connection::open_in_memory().unwrap();
        watch_preview(&conn, 123, 126);
        apply(
            &conn,
            127,
            "ALTER TABLE session_plan_revisions ADD COLUMN later_change TEXT;",
        );
        if let Some(version) = missing {
            conn.execute("DELETE FROM schema_migrations WHERE version=?1", [version])
                .unwrap();
        }
        let before = snapshot(&conn);
        let tx = conn.transaction().unwrap();
        let result = super::align(&tx);
        assert_eq!(result.is_err(), missing.is_some(), "missing={missing:?}");
        assert_eq!(snapshot(&tx), before);
    }
}

fn watch_preview(conn: &Connection, first: i64, latest: i64) {
    preview(conn, first, latest - 1);
    apply(conn, latest, sql!("threads/step_watches.sql"));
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
fn watch_previews_preserve_pending_delivery_and_claims_across_rollback_and_reopen() {
    for (first, latest) in [(119, 121), (120, 123), (121, 124), (122, 125)] {
        let dir = crate::testing::TempDir::new();
        let path = dir.path().join("watch.db");
        let mut conn = Connection::open(&path).unwrap();
        watch_preview(&conn, first, latest);
        // Crew decisions is absent in all four previews. Fail its insertion
        // only after the original Watch timestamp has moved to 126.
        conn.execute_batch(&format!(
            "CREATE TRIGGER fail_decisions BEFORE INSERT ON schema_migrations
             WHEN NEW.version=122 AND EXISTS (
                 SELECT 1 FROM schema_migrations WHERE version=126 AND applied_at='original-{latest}')
             BEGIN SELECT RAISE(ABORT, 'after watch remap'); END;"
        ))
        .unwrap();
        let before = snapshot(&conn);
        let error = migrate(&mut conn).unwrap_err();
        assert!(error.to_string().contains("after watch remap"));
        drop(conn);
        let mut conn = Connection::open(&path).unwrap();
        assert_eq!(snapshot(&conn), before);
        check_watch(&conn);
        conn.execute_batch("DROP TRIGGER fail_decisions").unwrap();
        let upgrade = migrate(&mut conn).unwrap().unwrap();
        assert_eq!(
            (upgrade.from, upgrade.to),
            (latest, MIGRATIONS.last().unwrap().0)
        );
        drop(conn);
        let mut conn = Connection::open(&path).unwrap();
        check_schema(&mut conn);
        check_preview(&conn, first, latest - 1);
        check_watch(&conn);
        let timestamp: String = conn
            .query_row(
                "SELECT applied_at FROM schema_migrations WHERE version=126",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(timestamp, format!("original-{latest}"));
    }
}

#[test]
fn mixed_or_modified_watch_previews_are_rejected_before_remapping() {
    for (first, latest) in [(119, 121), (120, 123), (121, 124), (122, 125)] {
        for drift in [
            "ALTER TABLE step_watches ADD COLUMN extra TEXT",
            "DROP INDEX step_watch_project",
            "DROP INDEX step_watch_owner;
             CREATE INDEX step_watch_owner ON step_watches(thread_id,repo_id,number) WHERE active",
            "DROP INDEX step_watch_pending;
             CREATE INDEX step_watch_pending ON step_watches(pending)",
            "DELETE FROM schema_migrations WHERE version=120",
            if first == 119 {
                PLAN_SQL[2]
            } else {
                "DROP TABLE session_plan_continuations"
            },
        ] {
            let mut conn = Connection::open_in_memory().unwrap();
            watch_preview(&conn, first, latest);
            conn.execute_batch(drift).unwrap();
            let before = snapshot(&conn);
            let error = migrate(&mut conn).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("Unrecognized session plan migration history")
            );
            assert_eq!(snapshot(&conn), before);
            check_watch(&conn);
        }
    }
}

#[test]
fn a_contiguous_ledger_cannot_authorize_an_unreleased_watch_combination() {
    // Each has a complete set of independently valid DDL objects and one
    // marker per object group, but the Watch release never followed this prefix.
    for (first, latest) in [
        (119, 122),
        (120, 122),
        (121, 123),
        (122, 123),
        (122, 124),
        (123, 124),
        (123, 125),
    ] {
        let mut conn = Connection::open_in_memory().unwrap();
        watch_preview(&conn, first, latest);
        let before = snapshot(&conn);
        assert!(migrate(&mut conn).is_err());
        assert_eq!(snapshot(&conn), before);
        check_watch(&conn);
    }
}

#[test]
fn partial_or_malformed_parent_run_schema_cannot_claim_version_121() {
    let official = sql!("threads/thread_parent_run.sql");
    for ddl in [
        "ALTER TABLE threads ADD COLUMN parent_run_id TEXT;".to_owned(),
        "CREATE INDEX threads_by_parent_run ON threads(parent_thread_id);".to_owned(),
        official.replace("parent_run_id TEXT", "parent_run_id INTEGER"),
        official.replace("parent_run_id TEXT", "parent_run_id TEXT DEFAULT 'unknown'"),
        official.replace(
            "parent_run_id TEXT",
            "parent_run_id TEXT NOT NULL DEFAULT ''",
        ),
        official.replace("parent_run_id TEXT", "parent_run_id TEXT COLLATE NOCASE"),
        official.replace(
            "parent_thread_id, parent_run_id",
            "parent_run_id, parent_thread_id",
        ),
    ] {
        let mut conn = Connection::open_in_memory().unwrap();
        shipped(&conn, 120);
        apply(&conn, 121, &ddl);
        let before = snapshot(&conn);
        assert!(migrate(&mut conn).is_err(), "{ddl}");
        assert_eq!(snapshot(&conn), before);
    }
}

#[test]
fn an_unrecorded_parent_run_migration_cannot_replace_a_preview_marker() {
    let mut conn = Connection::open_in_memory().unwrap();
    preview(&conn, 121, 123);
    conn.execute_batch(sql!("threads/thread_parent_run.sql"))
        .unwrap();
    let before = snapshot(&conn);
    assert!(migrate(&mut conn).is_err());
    assert_eq!(snapshot(&conn), before);
    assert_eq!(
        number(&conn, "SELECT COUNT(*) FROM session_plan_revisions"),
        2
    );
}
