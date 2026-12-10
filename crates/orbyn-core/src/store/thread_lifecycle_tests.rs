//! Thread lifecycle, search, automatic continuations, upgrade reports and related store cases, split from `tests.rs`.

use orbyn_contracts::{AgUiEvent, RunState};
use serde_json::json;

use super::tests::{admit, fixture, running};
use super::*;
use crate::error::CoreError;
use crate::testing::TempDir;

fn rules(now: i64, days: Option<i64>) -> LifecycleRules {
    LifecycleRules {
        now,
        idle_seconds: days.map(|days| days * 86_400),
        keep_pull_requests: false,
    }
}

const DAY: i64 = 86_400;

fn patch() -> orbyn_contracts::UpdateThread {
    orbyn_contracts::UpdateThread::default()
}

#[test]
fn idle_threads_settle_but_recent_or_opted_out_ones_stay() {
    let f = fixture();
    let now = crate::util::unix_now();
    assert!(
        f.store
            .lifecycle_tick(rules(now, Some(3)))
            .unwrap()
            .settled
            .is_empty()
    );
    let later = now + 4 * DAY;
    assert!(
        f.store
            .lifecycle_tick(rules(later, None))
            .unwrap()
            .settled
            .is_empty()
    );

    let mut disabled = patch();
    disabled.auto_settle = Some(orbyn_contracts::AutoSettleChoice::Disabled);
    f.store.update_thread(&f.thread, &disabled, "t").unwrap();
    assert!(
        f.store
            .lifecycle_tick(rules(later, Some(3)))
            .unwrap()
            .settled
            .is_empty()
    );

    let mut enabled = patch();
    enabled.auto_settle = Some(orbyn_contracts::AutoSettleChoice::Enabled);
    f.store.update_thread(&f.thread, &enabled, "t").unwrap();
    let report = f.store.lifecycle_tick(rules(later, None)).unwrap();
    assert_eq!(report.settled, std::slice::from_ref(&f.thread));
}

#[test]
fn a_running_thread_or_child_never_auto_settles() {
    let f = fixture();
    let later = crate::util::unix_now() + 10 * DAY;
    let project = f.store.thread(&f.thread).unwrap().project_id;
    let child = f
        .store
        .create_thread(NewThread {
            project_id: project,
            title: "child".into(),
            engine: "fake".into(),
            model: None,
            cwd: "/repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(f.thread.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let run = running(&f.store, &child.id);
    let report = f.store.lifecycle_tick(rules(later, Some(3))).unwrap();
    assert!(report.settled.is_empty(), "{report:?}");
    assert!(matches!(
        f.store.delete_thread(&f.thread, "t"),
        Err(CoreError::ThreadBusy)
    ));
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    assert_eq!(f.store.delete_thread(&f.thread, "t").unwrap().len(), 2);
    assert!(f.store.thread(&child.id).is_err());
}

#[test]
fn unsettle_holds_off_auto_settle_until_new_activity() {
    let f = fixture();
    let later = crate::util::unix_now() + 10 * DAY;
    let mut settle = patch();
    settle.settled = Some(true);
    f.store.update_thread(&f.thread, &settle, "t").unwrap();
    let mut unsettle = patch();
    unsettle.settled = Some(false);
    f.store.update_thread(&f.thread, &unsettle, "t").unwrap();
    assert!(
        f.store
            .lifecycle_tick(rules(later, Some(3)))
            .unwrap()
            .settled
            .is_empty()
    );
    let run = running(&f.store, &f.thread);
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    let report = f.store.lifecycle_tick(rules(later, Some(3))).unwrap();
    assert_eq!(report.settled, std::slice::from_ref(&f.thread));
}

#[test]
fn due_snooze_wakes_unread_and_early_one_stays() {
    let f = fixture();
    let now = crate::util::unix_now();
    let mut snooze = patch();
    snooze.snoozed_until = Some("2999-01-01T00:00:00Z".into());
    f.store.update_thread(&f.thread, &snooze, "t").unwrap();
    assert!(
        f.store
            .lifecycle_tick(rules(now, None))
            .unwrap()
            .woken
            .is_empty()
    );
    let end = crate::util::parse_time("2999-01-01T00:00:01Z").unwrap();
    let report = f.store.lifecycle_tick(rules(end, None)).unwrap();
    assert_eq!(report.woken, std::slice::from_ref(&f.thread));
    let thread = f.store.thread(&f.thread).unwrap();
    let lifecycle = thread.lifecycle.unwrap();
    assert!(lifecycle.snoozed_until.is_none());
    assert!(lifecycle.unread);
}

#[test]
fn snoozed_threads_do_not_auto_settle_and_lifecycle_changes_reach_followers() {
    let f = fixture();
    let receiver = f.store.hub().subscribe(&f.thread);
    let mut snooze = patch();
    snooze.snoozed_until = Some("2999-01-01T00:00:00Z".into());
    f.store.update_thread(&f.thread, &snooze, "t").unwrap();
    assert!(receiver.has_changed().unwrap());
    let later = crate::util::unix_now() + 10 * DAY;
    assert!(
        f.store
            .lifecycle_tick(rules(later, Some(3)))
            .unwrap()
            .settled
            .is_empty()
    );
}

#[test]
fn old_rows_gain_lifecycle_defaults() {
    let f = fixture();
    let lifecycle = f.store.thread(&f.thread).unwrap().lifecycle.unwrap();
    assert!(!lifecycle.unread);
    assert!(lifecycle.parent_thread_id.is_none());
}

fn say(store: &Store, run: &str, id: &str, role: &str, parts: &[&str]) {
    let start = AgUiEvent::TextMessageStart {
        message_id: id.into(),
        role: role.into(),
    };
    store.append_run_event(run, &start).unwrap();
    for part in parts {
        let content = AgUiEvent::TextMessageContent {
            message_id: id.into(),
            delta: (*part).into(),
        };
        store.append_run_event(run, &content).unwrap();
    }
}

#[test]
fn every_word_must_be_in_one_message_even_across_events() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    say(&f.store, &run, "a", "user", &["fix the lo", "gin page"]);
    say(&f.store, &run, "b", "assistant", &["the login"]);
    say(&f.store, &run, "c", "assistant", &["page only"]);
    let scope = crate::conversation::search::SearchScope::default();
    let found = f.store.search_messages("PAGE login", &scope).unwrap();
    assert_eq!(found.hits.len(), 1, "{found:?}");
    assert_eq!(found.hits[0].message_id, "a");
    assert_eq!(found.hits[0].role, "user");
    assert_eq!(found.hits[0].snippet, "fix the login page");
    assert!(found.hits[0].seq > 0);
}

#[test]
fn an_id_reused_on_a_later_turn_is_a_second_message() {
    let f = fixture();
    let first = running(&f.store, &f.thread);
    say(&f.store, &first, "msg", "assistant", &["alpha words"]);
    f.store
        .finish_run(&first, RunState::Completed, None)
        .unwrap();
    let second = running(&f.store, &f.thread);
    say(&f.store, &second, "msg", "assistant", &["bravo words"]);
    let scope = crate::conversation::search::SearchScope::default();
    assert_eq!(
        f.store.search_messages("words", &scope).unwrap().hits.len(),
        2
    );
    assert!(
        f.store
            .search_messages("alpha bravo", &scope)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn search_folds_any_script_and_short_queries_read_nothing() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    say(&f.store, &run, "a", "assistant", &["ÉCOLE 登录页面 ok"]);
    let scope = crate::conversation::search::SearchScope::default();
    let search = |query: &str| f.store.search_messages(query, &scope).unwrap();
    assert_eq!(search("école").hits.len(), 1, "non-ASCII case folds");
    assert_eq!(
        search("登录").hits.len(),
        1,
        "two CJK characters are enough"
    );
    let lone = search("登");
    assert!(lone.too_short && lone.hits.is_empty());
    assert!(search("ok").too_short);
    assert!(search("   ").too_short);
    assert_eq!(
        search("登录 ok").hits.len(),
        1,
        "a short word must still match"
    );
    assert!(search("登录 no").hits.is_empty());
    assert!(
        search("100%").hits.is_empty(),
        "a percent is not a wildcard"
    );
    assert!(search("o_k").hits.is_empty(), "nor is an underscore");
}

#[test]
fn old_logs_fill_the_search_table_with_the_migration() {
    let f = fixture();
    let run = running(&f.store, &f.thread);
    say(&f.store, &run, "a", "user", &["part one ", "part two"]);
    say(&f.store, &run, "b", "assistant", &["other"]);
    let conn = rusqlite::Connection::open(&f.path).unwrap();
    conn.execute_batch("DROP TABLE thread_messages").unwrap();
    let (_, migration) = super::migrations::MIGRATIONS
        .iter()
        .find(|(version, _)| *version == 14)
        .unwrap();
    conn.execute_batch(migration).unwrap();
    let scope = crate::conversation::search::SearchScope::default();
    let found = f.store.search_messages("one two", &scope).unwrap();
    assert_eq!(found.hits.len(), 1);
    assert_eq!(found.hits[0].role, "user");
    assert_eq!(found.hits[0].snippet, "part one part two");
}

#[test]
fn a_limit_stop_schedules_only_what_was_asked_and_settling_clears_it() {
    let f = fixture();
    let later = "2999-01-01T00:00:00Z";
    let stop = |resume, snooze, resets_at: Option<&str>| LimitStop {
        message: "Out of usage".into(),
        resets_at: resets_at.map(str::to_owned),
        resume,
        snooze,
    };
    let lifecycle = |store: &Store| store.thread(&f.thread).unwrap().lifecycle.unwrap();
    f.store
        .stop_on_limit(&f.thread, &stop(false, true, None))
        .unwrap();
    let saved = lifecycle(&f.store);
    assert_eq!(saved.limit.as_ref().unwrap().message, "Out of usage");
    assert_eq!(saved.limit.unwrap().resume_at, None);
    assert_eq!(
        saved.snoozed_until, None,
        "no reset, nothing to snooze until"
    );

    f.store
        .stop_on_limit(&f.thread, &stop(true, true, Some(later)))
        .unwrap();
    let saved = lifecycle(&f.store);
    assert_eq!(saved.limit.unwrap().resume_at.as_deref(), Some(later));
    assert_eq!(saved.snoozed_until.as_deref(), Some(later));
    let now = crate::util::unix_now();
    assert!(f.store.due_resumes(now).unwrap().is_empty());
    let end = crate::util::parse_time(later).unwrap();
    assert_eq!(
        f.store.due_resumes(end).unwrap(),
        std::slice::from_ref(&f.thread)
    );

    let mut settle = patch();
    settle.settled = Some(true);
    f.store.update_thread(&f.thread, &settle, "t").unwrap();
    assert!(lifecycle(&f.store).limit.is_none());
    assert!(f.store.due_resumes(end).unwrap().is_empty());
}

#[test]
fn only_an_early_end_to_a_snooze_leaves_a_note() {
    let f = fixture();
    let woke = |store: &Store| store.thread(&f.thread).unwrap().lifecycle.unwrap().woke_at;
    let mut snooze = patch();
    snooze.snoozed_until = Some("2999-01-01T00:00:00Z".into());
    f.store.update_thread(&f.thread, &snooze, "t").unwrap();
    let mut wake = patch();
    wake.wake = Some(true);
    f.store.update_thread(&f.thread, &wake, "t").unwrap();
    assert!(
        woke(&f.store).is_none(),
        "waking it yourself is no surprise"
    );

    let run = running(&f.store, &f.thread);
    f.store.update_thread(&f.thread, &snooze, "t").unwrap();
    f.store.finish_run(&run, RunState::Failed, None).unwrap();
    assert!(woke(&f.store).is_some());

    let mut dismiss = patch();
    dismiss.dismiss_woke = Some(true);
    f.store.update_thread(&f.thread, &dismiss, "t").unwrap();
    assert!(woke(&f.store).is_none());
}

#[test]
fn automatic_continuations_run_out_and_your_message_resets_them() {
    let f = fixture();
    for _ in 0..3 {
        assert!(f.store.take_resume_try(&f.thread, 3).unwrap());
    }
    assert!(!f.store.take_resume_try(&f.thread, 3).unwrap());
    let run = running(&f.store, &f.thread);
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    assert!(f.store.take_resume_try(&f.thread, 3).unwrap());
}

#[test]
fn a_refunded_continuation_leaves_the_tries_for_a_start_that_runs() {
    let f = fixture();
    for _ in 0..3 {
        assert!(f.store.take_resume_try(&f.thread, 3).unwrap());
        f.store.refund_resume_try(&f.thread).unwrap();
    }
    // Three refused starts used nothing: all three tries are still there.
    for _ in 0..3 {
        assert!(f.store.take_resume_try(&f.thread, 3).unwrap());
    }
    assert!(!f.store.take_resume_try(&f.thread, 3).unwrap());
    // A refund never goes below zero.
    let run = running(&f.store, &f.thread);
    f.store.finish_run(&run, RunState::Completed, None).unwrap();
    f.store.refund_resume_try(&f.thread).unwrap();
    assert!(f.store.take_resume_try(&f.thread, 3).unwrap());
}

fn permission_updates(store: &Store, thread: &str) -> Vec<serde_json::Value> {
    store
        .events_after(thread, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|event| match event.event {
            AgUiEvent::Custom { name, value } if name == "permission.updated" => Some(value),
            _ => None,
        })
        .collect()
}

#[test]
fn a_mode_change_during_a_live_run_says_it_applies_next_run() {
    let f = fixture();
    let mut change = patch();
    change.permission_mode = Some(orbyn_contracts::PermissionMode::Auto);
    // No run: the change simply applies, so nothing is announced.
    f.store.update_thread(&f.thread, &change, "t").unwrap();
    assert!(permission_updates(&f.store, &f.thread).is_empty());
    // A run that has not started yet is not announced.
    let queued = admit(&f.store, &f.thread).unwrap();
    f.store.update_thread(&f.thread, &change, "t").unwrap();
    assert!(permission_updates(&f.store, &f.thread).is_empty());
    f.store.mark_starting(&queued.id).unwrap();
    f.store.mark_running(&queued.id).unwrap();
    change.permission_mode = Some(orbyn_contracts::PermissionMode::FullAccess);
    f.store.update_thread(&f.thread, &change, "t").unwrap();
    assert_eq!(
        permission_updates(&f.store, &f.thread),
        vec![json!({ "mode": "full_access", "applies": "next_run" })]
    );
}

/// A run keeps whether Crew queued its prompt; a plain message, and a row from before the
/// flag existed, are the person's.
#[test]
fn a_run_keeps_whether_crew_queued_its_prompt() {
    let f = fixture();
    let person = f
        .store
        .enqueue(
            &f.thread,
            "hello",
            &[],
            &orbyn_contracts::ModelSelection::default(),
        )
        .unwrap();
    let (first, _) = f.store.admit_next(&f.thread, "t").unwrap().unwrap();
    assert!(!f.store.run_is_crew_note(&first.id).unwrap(), "{person:?}");
    f.store.mark_starting(&first.id).unwrap();
    f.store.mark_running(&first.id).unwrap();
    f.store
        .finish_run(&first.id, RunState::Completed, None)
        .unwrap();
    f.store
        .enqueue_crew_note(
            &f.thread,
            "result",
            &[],
            &orbyn_contracts::ModelSelection::default(),
        )
        .unwrap();
    let (second, _) = f.store.admit_next(&f.thread, "t").unwrap().unwrap();
    assert!(f.store.run_is_crew_note(&second.id).unwrap());
    assert!(!f.store.run_is_crew_note(&first.id).unwrap());
    assert!(!f.store.run_is_crew_note("no-such-run").unwrap());
}

#[test]
fn only_an_upgraded_database_reports_its_upgrade() {
    let dir = TempDir::new();
    let fresh = Store::open(&dir.path().join("fresh.db"), "a").unwrap();
    assert!(
        fresh.upgrade().is_none(),
        "a new database is created, not upgraded"
    );
    let path = dir.path().join("old.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    // Every migration but the newest, so this never goes stale as migrations are added.
    let (applied, _) =
        super::migrations::MIGRATIONS.split_at(super::migrations::MIGRATIONS.len() - 1);
    let previous = applied.last().unwrap().0;
    for (version, sql) in applied {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    drop(conn);
    let latest = super::migrations::MIGRATIONS.last().unwrap().0;
    let store = Store::open(&path, "b").unwrap();
    assert_eq!(
        store.upgrade(),
        Some(orbyn_contracts::DatabaseUpgrade {
            from: previous,
            to: latest,
        })
    );
    drop(store);
    // The next start finds nothing to do.
    assert!(Store::open(&path, "c").unwrap().upgrade().is_none());
}

#[test]
fn a_database_that_ran_27_without_the_run_links_gets_them_in_28() {
    let dir = TempDir::new();
    let path = dir.path().join("at27.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in super::migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version <= 27)
    {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    let has = |table: &str, column: &str| -> bool {
        conn.prepare(&format!("PRAGMA table_info({table})"))
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .any(|name| name.unwrap() == column)
    };
    assert!(!has("runs", "queued_message_id") && !has("task_runs", "queued_id"));
    drop(conn);

    let store = Store::open(&path, "a").unwrap();
    assert_eq!(
        store.upgrade(),
        Some(orbyn_contracts::DatabaseUpgrade {
            from: 27,
            to: super::migrations::MIGRATIONS.last().unwrap().0,
        })
    );
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let has = |table: &str, column: &str| -> bool {
        conn.prepare(&format!("PRAGMA table_info({table})"))
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .any(|name| name.unwrap() == column)
    };
    assert!(has("runs", "queued_message_id") && has("task_runs", "queued_id"));
}

#[test]
fn a_native_revert_needs_the_runs_own_turn_in_the_threads_session() {
    let f = fixture();
    let first = running(&f.store, &f.thread);
    f.store.set_engine_session(&first, "session-1").unwrap();
    f.store.set_engine_turn(&first, "turn-a").unwrap();
    f.store
        .finish_run(&first, RunState::Completed, None)
        .unwrap();
    let second = running(&f.store, &f.thread);
    f.store.set_engine_session(&second, "session-1").unwrap();
    assert!(
        f.store
            .native_revert_point(&f.thread, &second)
            .unwrap()
            .is_none(),
        "no turn yet"
    );
    f.store.set_engine_turn(&second, "turn-b").unwrap();
    f.store.set_engine_turn(&second, "turn-c").unwrap();
    f.store
        .finish_run(&second, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store.native_revert_point(&f.thread, &second).unwrap(),
        Some(("session-1".to_owned(), "turn-b".to_owned())),
        "the first turn stays"
    );
    // A session's first run may have carried a handoff; reverting it would lose that.
    assert!(
        f.store
            .native_revert_point(&f.thread, &first)
            .unwrap()
            .is_none()
    );
    f.store
        .writer()
        .execute(
            "UPDATE threads SET engine_session = 'session-2' WHERE id = ?1",
            [&f.thread],
        )
        .unwrap();
    assert!(
        f.store
            .native_revert_point(&f.thread, &second)
            .unwrap()
            .is_none(),
        "the thread moved to another session"
    );
}

/// The project issue-tracker binding (migration 89): one row per project, two names, a cascade from projects, and no
/// effect on the project row or the tracker connection.
#[test]
fn a_project_issue_tracker_binding_is_one_row_with_cascade() {
    let f = fixture();
    let project = f.store.list_projects().unwrap()[0].id.clone();
    let now = "2026-11-25T00:00:00Z";
    f.store
        .set_project_issue_tracker(&project, "gitlab", "team/app", now)
        .unwrap();
    assert_eq!(
        f.store
            .project_issue_tracker(&project)
            .unwrap()
            .map(|binding| (binding.tracker, binding.scope)),
        Some(("gitlab".to_owned(), "team/app".to_owned()))
    );
    {
        let conn = f.store.reader();
        let mut info = conn
            .prepare("PRAGMA table_info(project_issue_trackers)")
            .unwrap();
        let columns: Vec<(String, i64)> = info
            .query_map([], |row| Ok((row.get(1)?, row.get(5)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(
            columns,
            vec![
                ("project_id".to_owned(), 1),
                ("tracker".to_owned(), 0),
                ("scope".to_owned(), 0),
                ("created_at".to_owned(), 0),
            ],
            "the four columns, project_id the primary key"
        );
        let mut keys = conn
            .prepare("PRAGMA foreign_key_list(project_issue_trackers)")
            .unwrap();
        let foreign: Vec<(String, String, String)> = keys
            .query_map([], |row| Ok((row.get(2)?, row.get(3)?, row.get(6)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(
            foreign,
            vec![(
                "projects".to_owned(),
                "project_id".to_owned(),
                "CASCADE".to_owned()
            )],
            "a removed project takes its binding"
        );
    }
    // A bind and an unbind leave the project row and the tracker connection untouched.
    f.store
        .put_tracker(
            &TrackerConnection {
                tracker: orbyn_contracts::TrackerKind::Gitlab,
                host: Some("https://gitlab.example.test".into()),
                scopes: vec!["team/app".into()],
            },
            now,
        )
        .unwrap();
    f.store.clear_project_issue_tracker(&project).unwrap();
    assert!(f.store.project_issue_tracker(&project).unwrap().is_none());
    assert!(f.store.project(&project).is_ok());
    assert_eq!(f.store.tracker_connections().unwrap().len(), 1);
    // Deleting the project cascades the binding away; the connection stays. The fixture's own project keeps a thread,
    // so this uses a bare project row: the app removes a project softly, but the table's cascade is what is tested.
    let bare = f
        .store
        .add_project(crate::store::NewProject {
            path: "/binding-cascade",
            name: "binding",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    f.store
        .set_project_issue_tracker(&bare.id, "gitlab", "team/app", now)
        .unwrap();
    f.store
        .commit(|tx, _| {
            tx.execute("DELETE FROM projects WHERE id = ?1", [&bare.id])?;
            Ok(())
        })
        .unwrap();
    assert!(f.store.project_issue_tracker(&bare.id).unwrap().is_none());
    assert_eq!(f.store.tracker_connections().unwrap().len(), 1);
}

#[test]
fn record_rewind_session_move_updates_kept_runs_and_preserves_terminal_trigger() {
    let f = fixture();
    let r1 = running(&f.store, &f.thread);
    f.store.set_engine_session(&r1, "s1").unwrap();
    f.store.set_engine_turn(&r1, "t1").unwrap();
    f.store.finish_run(&r1, RunState::Completed, None).unwrap();

    let r2 = running(&f.store, &f.thread);
    f.store.set_engine_session(&r2, "s1").unwrap();
    f.store.set_engine_turn(&r2, "t2").unwrap();
    f.store.finish_run(&r2, RunState::Completed, None).unwrap();

    let r3 = running(&f.store, &f.thread);
    f.store.set_engine_session(&r3, "s1").unwrap();
    f.store.set_engine_turn(&r3, "t3").unwrap();
    f.store.finish_run(&r3, RunState::Completed, None).unwrap();

    let through = f.store.seq_before_run(&f.thread, &r3).unwrap();
    let audit = AuditRecord {
        actor: "tester".into(),
        action: "thread.rewind".into(),
        target: f.thread.clone(),
        decision: None,
        source: "user".into(),
        thread_id: Some(f.thread.clone()),
        run_id: None,
        detail: json!({ "through": through, "native": true }),
    };
    f.store
        .record_rewind(
            &f.thread,
            through,
            None,
            Some(NativeSessionMove {
                before_run_id: &r3,
                old_session: "s1",
                new_session: "s2",
            }),
            &audit,
            true,
        )
        .unwrap();

    assert_eq!(
        f.store.engine_session(&f.thread).unwrap().as_deref(),
        Some("s2")
    );
    assert_eq!(
        f.store.native_revert_point(&f.thread, &r2).unwrap(),
        Some(("s2".to_owned(), "t2".to_owned()))
    );
    let session_of = |run_id: &str| -> Option<String> {
        f.store
            .reader()
            .query_row(
                "SELECT engine_session FROM runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(session_of(&r1).as_deref(), Some("s2"));
    assert_eq!(session_of(&r2).as_deref(), Some("s2"));
    assert_eq!(session_of(&r3).as_deref(), Some("s1"));

    // Terminal state trigger still prevents modifying terminal fields like state or error.
    assert!(
        f.store
            .writer()
            .execute("UPDATE runs SET state = 'running' WHERE id = ?1", [&r1])
            .is_err()
    );
    assert!(
        f.store
            .writer()
            .execute("UPDATE runs SET error = 'changed' WHERE id = ?1", [&r1])
            .is_err()
    );
}

#[test]
fn native_fork_point_and_store_fork_thread_handle_session_and_handoff() {
    let f = fixture();
    let r1 = running(&f.store, &f.thread);
    f.store.set_engine_session(&r1, "s1").unwrap();
    f.store.set_engine_turn(&r1, "t1").unwrap();
    f.store.finish_run(&r1, RunState::Completed, None).unwrap();

    let r2 = running(&f.store, &f.thread);
    f.store.set_engine_session(&r2, "s1").unwrap();
    f.store.set_engine_turn(&r2, "t2").unwrap();
    f.store.finish_run(&r2, RunState::Completed, None).unwrap();

    assert_eq!(
        f.store.native_fork_point(&f.thread, None, false).unwrap(),
        Some(("s1".to_owned(), None))
    );
    assert_eq!(
        f.store
            .native_fork_point(&f.thread, Some(&r1), false)
            .unwrap(),
        Some(("s1".to_owned(), Some("t1".to_owned())))
    );
    assert_eq!(
        f.store
            .native_fork_point(&f.thread, Some(&r2), true)
            .unwrap(),
        Some(("s1".to_owned(), Some("t1".to_owned())))
    );
    assert_eq!(
        f.store
            .native_fork_point(&f.thread, Some(&r1), true)
            .unwrap(),
        None
    );

    let parent = f.store.thread(&f.thread).unwrap();
    let through = f.store.latest_seq(&f.thread).unwrap();
    let native_child = f
        .store
        .fork_thread(&parent, through, "Native fork", "fork", Some("s1-fork"))
        .unwrap();
    assert_eq!(
        f.store.engine_session(&native_child.id).unwrap().as_deref(),
        Some("s1-fork")
    );
    assert!(f.store.pending_handoff(&native_child.id).unwrap().is_none());

    let handoff_child = f
        .store
        .fork_thread(&parent, through, "Handoff fork", "fork", None)
        .unwrap();
    assert!(f.store.engine_session(&handoff_child.id).unwrap().is_none());
    assert!(
        f.store
            .pending_handoff(&handoff_child.id)
            .unwrap()
            .is_some()
    );

    // Once a handoff is waiting on the parent, native_fork_point returns None.
    f.store.set_handoff(&f.thread, "pending handoff").unwrap();
    assert_eq!(
        f.store.native_fork_point(&f.thread, None, false).unwrap(),
        None
    );
}
