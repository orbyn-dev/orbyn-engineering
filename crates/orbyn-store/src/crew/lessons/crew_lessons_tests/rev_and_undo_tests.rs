//! Revision concurrency, soft-delete undo, purge, and migration 104 tests.

use super::*;
use crate::util::{format_unix, unix_now};

#[test]
fn migration_84_adds_rev_the_undo_and_the_forgotten_table() {
    let versions: Vec<i64> = migrations::MIGRATIONS.iter().map(|(v, _)| *v).collect();
    assert!(versions.windows(2).all(|w| w[1] == w[0] + 1));
    assert!(versions.contains(&84));

    let (_dir, store) = open();
    let written = store
        .write_crew_lesson(lesson(
            "repo",
            Some("p1"),
            "person",
            "Use pnpm, not npm.",
            None,
        ))
        .unwrap()
        .unwrap();
    assert_eq!(written.rev, 1);
    assert_eq!(written.deleted_at, None);
    let forgotten: i64 = store
        .reader()
        .query_row("SELECT COUNT(*) FROM crew_lessons_forgotten", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(forgotten, 0);
}

#[test]
fn a_soft_deleted_lesson_is_hidden_from_every_read_and_undo_restores_it_with_a_new_rev() {
    let (_dir, store) = open();
    let written = store
        .write_crew_lesson(lesson(
            "repo",
            Some("p1"),
            "person",
            "Use pnpm, not npm.",
            None,
        ))
        .unwrap()
        .unwrap();
    let deleted_at = store.delete_crew_lesson(&written.id, 1).unwrap();
    assert!(!deleted_at.is_empty());

    assert_eq!(store.crew_lesson(&written.id).unwrap(), None);
    assert!(store.crew_lessons("repo", Some("p1")).unwrap().is_empty());
    assert!(
        store
            .crew_lessons_for_brief("repo", Some("p1"))
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.crew_lessons_counts("p1").unwrap(), (0, 0, 0));
    let hidden = store
        .crew_lesson_including_deleted(&written.id)
        .unwrap()
        .unwrap();
    assert_eq!(hidden.rev, 1, "a soft delete keeps the rev the person saw");
    assert_eq!(hidden.deleted_at.as_deref(), Some(deleted_at.as_str()));

    let restored = store.undo_delete_crew_lesson(&written.id).unwrap();
    assert_eq!(restored.rev, 2);
    assert_eq!(restored.deleted_at, None);
    assert_eq!(
        store.crew_lesson(&written.id).unwrap().unwrap(),
        restored,
        "the restored lesson reads again"
    );
    assert_eq!(
        actions(&store),
        [
            "crew.lesson.learn",
            "crew.lesson.delete",
            "crew.lesson.undo"
        ]
    );
    assert!(matches!(
        store.undo_delete_crew_lesson(&written.id),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn undo_after_the_window_or_without_a_delete_is_not_found() {
    let (_dir, store) = open();
    let deleted = store
        .write_crew_lesson(lesson("repo", Some("p1"), "person", "Deleted.", None))
        .unwrap()
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE crew_lessons SET deleted_at = ?1 WHERE id = ?2",
            rusqlite::params![format_unix(unix_now() - 60), &deleted.id],
        )
        .unwrap();
    assert!(matches!(
        store.undo_delete_crew_lesson(&deleted.id),
        Err(CoreError::NotFound(_))
    ));

    let live = store
        .write_crew_lesson(lesson("repo", Some("p1"), "person", "Live.", None))
        .unwrap()
        .unwrap();
    assert!(matches!(
        store.undo_delete_crew_lesson(&live.id),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn undo_into_a_refilled_repository_scope_hides_one_instead_of_exceeding_the_cap() {
    let (_dir, store) = open();
    let mut written = Vec::new();
    for n in 0..REPO_CAP {
        written.push(
            store
                .write_crew_lesson(lesson(
                    "repo",
                    Some("p1"),
                    "person",
                    &format!("Repository lesson {n}."),
                    None,
                ))
                .unwrap()
                .unwrap(),
        );
    }
    let undone = written[0].clone();
    store.delete_crew_lesson(&undone.id, undone.rev).unwrap();
    // The deleted lesson is not counted, so this write fills the scope back up to the cap.
    store
        .write_crew_lesson(lesson(
            "repo",
            Some("p1"),
            "person",
            "A replacement lesson.",
            None,
        ))
        .unwrap()
        .unwrap();

    let restored = store.undo_delete_crew_lesson(&undone.id).unwrap();
    assert_eq!(restored.deleted_at, None);
    assert!(
        !restored.hidden_by_cap,
        "the undone lesson is never the one hidden"
    );

    let rows = store.crew_lessons("repo", Some("p1")).unwrap();
    let visible: Vec<&CrewLesson> = rows.iter().filter(|lesson| !lesson.hidden_by_cap).collect();
    assert_eq!(visible.len(), REPO_CAP as usize);
    assert!(visible.iter().any(|lesson| lesson.id == undone.id));
    let hidden: Vec<&CrewLesson> = rows.iter().filter(|lesson| lesson.hidden_by_cap).collect();
    assert_eq!(hidden.len(), 1);
    assert_ne!(hidden[0].id, undone.id);
    assert_eq!(
        store.crew_lessons_counts("p1").unwrap(),
        (REPO_CAP, 0, 1),
        "the scope is still full, and the overflow is hidden rather than deleted"
    );

    let hide_rows: i64 = store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM audit_events
             WHERE action = 'crew.lesson.hide' AND target = ?1",
            [&hidden[0].id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(hide_rows, 1, "the hidden lesson has its cap audit row");
}

#[test]
fn a_wrong_rev_refuses_every_lesson_change_and_writes_nothing() {
    let (_dir, store) = open();
    let written = store
        .write_crew_lesson(lesson("repo", Some("p1"), "person", "Use pnpm.", None))
        .unwrap()
        .unwrap();
    assert_stale(
        store
            .edit_crew_lesson(&written.id, "Changed.", false, 9)
            .unwrap_err(),
    );
    assert_stale(
        store
            .set_crew_lesson_state(&written.id, false, 9)
            .unwrap_err(),
    );
    assert_stale(
        store
            .set_crew_lesson_state(&written.id, true, 9)
            .unwrap_err(),
    );
    assert_stale(store.promote_crew_lesson(&written.id, 9).unwrap_err());
    assert_stale(store.delete_crew_lesson(&written.id, 9).unwrap_err());
    let global = store
        .write_crew_lesson(lesson("global", None, "person", "Global.", None))
        .unwrap()
        .unwrap();
    assert_stale(store.demote_crew_lesson(&global.id, "p1", 9).unwrap_err());

    assert_eq!(store.crew_lesson(&written.id).unwrap().unwrap(), written);
    assert_eq!(
        store.crew_lesson(&global.id).unwrap().unwrap(),
        global,
        "a refused write leaves the lesson as it was"
    );
    assert_eq!(actions(&store), ["crew.lesson.learn", "crew.lesson.learn"]);
}

#[test]
fn a_rev_bumps_on_every_visible_change_and_not_on_use_counting_or_the_soft_delete() {
    let (_dir, store) = open();
    let written = store
        .write_crew_lesson(lesson("repo", Some("p1"), "person", "Use pnpm.", None))
        .unwrap()
        .unwrap();
    assert_eq!(written.rev, 1);

    let edited = store
        .edit_crew_lesson(&written.id, "Use pnpm, not npm.", false, 1)
        .unwrap();
    assert_eq!(edited.rev, 2);
    assert!(edited.edited_by_person);
    assert_eq!(edited.source, written.source);
    assert_eq!(edited.fingerprint, written.fingerprint);

    let off = store.set_crew_lesson_state(&written.id, false, 2).unwrap();
    assert_eq!((off.state.as_str(), off.rev), ("disabled", 3));
    let on = store.set_crew_lesson_state(&written.id, true, 3).unwrap();
    assert_eq!((on.state.as_str(), on.rev), ("active", 4));

    let promoted = store.promote_crew_lesson(&written.id, 4).unwrap();
    assert_eq!(
        (
            promoted.scope.as_str(),
            promoted.project_id.as_deref(),
            promoted.rev
        ),
        ("global", None, 5)
    );
    let demoted = store.demote_crew_lesson(&written.id, "p1", 5).unwrap();
    assert_eq!(
        (
            demoted.scope.as_str(),
            demoted.project_id.as_deref(),
            demoted.rev
        ),
        ("repo", Some("p1"), 6)
    );

    store
        .create_crew_task_with_lessons(
            &brief(),
            &key(),
            "run-01",
            std::slice::from_ref(&written.id),
            &[],
        )
        .unwrap();
    let used = store.crew_lesson(&written.id).unwrap().unwrap();
    assert_eq!(used.uses, 1);
    assert_eq!(used.rev, 6, "a brief's use count is not a lesson change");
    assert!(used.last_used_at.is_some());

    store.delete_crew_lesson(&written.id, 6).unwrap();
    assert_eq!(
        store
            .crew_lesson_including_deleted(&written.id)
            .unwrap()
            .unwrap()
            .rev,
        6,
        "the soft delete leaves the rev the person saw"
    );
    assert_eq!(
        store.undo_delete_crew_lesson(&written.id).unwrap().rev,
        7,
        "undo is a visible change"
    );
}

#[test]
fn counts_cover_the_repository_and_global_lessons_and_leave_deleted_out() {
    let (_dir, store) = open();
    let hidden = store
        .write_crew_lesson(lesson("repo", Some("p1"), "person", "Hidden.", None))
        .unwrap()
        .unwrap();
    let disabled = store
        .write_crew_lesson(lesson("repo", Some("p1"), "person", "Disabled.", None))
        .unwrap()
        .unwrap();
    store.set_crew_lesson_state(&disabled.id, false, 1).unwrap();
    let global = store
        .write_crew_lesson(lesson("global", None, "person", "Global.", None))
        .unwrap()
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE crew_lessons SET hidden_by_cap = 1 WHERE id = ?1",
            [&hidden.id],
        )
        .unwrap();
    assert_eq!(store.crew_lessons_counts("p1").unwrap(), (1, 1, 1));

    store.delete_crew_lesson(&hidden.id, 1).unwrap();
    assert_eq!(
        store.crew_lessons_counts("p1").unwrap(),
        (1, 1, 0),
        "a deleted lesson is in no count"
    );
    assert_eq!(
        store.crew_lessons_counts("another-repo").unwrap(),
        (1, 0, 0),
        "another repository still sees the global lesson, never p1's"
    );
    assert_eq!(global.rev, 1);
}

#[test]
fn purge_after_the_undo_window_remembers_the_fingerprint_and_no_write_rewrites_it() {
    let (_dir, store) = open();
    let fingerprint = "e".repeat(64);
    let written = store
        .write_crew_lesson(lesson(
            "repo",
            Some("p1"),
            "fingerprint",
            "Checks failed before.",
            Some(&fingerprint),
        ))
        .unwrap()
        .unwrap();
    store.delete_crew_lesson(&written.id, 1).unwrap();

    // A cutoff before the deletion leaves the row alone.
    assert!(
        store
            .purge_deleted_lessons(&format_unix(unix_now() - 60))
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .crew_lesson_including_deleted(&written.id)
            .unwrap()
            .is_some()
    );

    // A cutoff after the window purges it, remembers its key and audits the purge.
    let purged = store
        .purge_deleted_lessons(&format_unix(unix_now() + 60))
        .unwrap();
    assert_eq!(purged.as_slice(), std::slice::from_ref(&written.id));
    assert_eq!(
        store.crew_lesson_including_deleted(&written.id).unwrap(),
        None
    );
    assert_eq!(
        actions(&store),
        [
            "crew.lesson.learn",
            "crew.lesson.delete",
            "crew.lesson.purge"
        ]
    );
    let forgotten: String = store
        .reader()
        .query_row(
            "SELECT fingerprint FROM crew_lessons_forgotten",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(forgotten, fingerprint);

    let again = store
        .write_crew_lesson(lesson(
            "repo",
            Some("p1"),
            "fingerprint",
            "The same failure again.",
            Some(&fingerprint),
        ))
        .unwrap();
    assert_eq!(again, None, "a forgotten fingerprint is never rewritten");
    assert!(store.crew_lessons("repo", Some("p1")).unwrap().is_empty());
    assert_eq!(
        actions(&store),
        [
            "crew.lesson.learn",
            "crew.lesson.delete",
            "crew.lesson.purge"
        ],
        "a refused rewrite writes no learn row"
    );
}

#[test]
fn demoting_into_a_full_repository_hides_one_and_bumps_its_rev() {
    let (_dir, store) = open();
    for n in 0..50 {
        store
            .write_crew_lesson(lesson(
                "repo",
                Some("p1"),
                "person",
                &format!("Repository lesson {n}."),
                None,
            ))
            .unwrap()
            .unwrap();
    }
    let global = store
        .write_crew_lesson(lesson("global", None, "person", "Global lesson.", None))
        .unwrap()
        .unwrap();
    let demoted = store.demote_crew_lesson(&global.id, "p1", 1).unwrap();
    assert_eq!(
        (
            demoted.scope.as_str(),
            demoted.project_id.as_deref(),
            demoted.rev
        ),
        ("repo", Some("p1"), 2)
    );
    let rows = store.crew_lessons("repo", Some("p1")).unwrap();
    assert_eq!(rows.len(), 51);
    let hidden: Vec<&CrewLesson> = rows.iter().filter(|lesson| lesson.hidden_by_cap).collect();
    assert_eq!(hidden.len(), 1);
    assert_ne!(hidden[0].id, demoted.id, "the demoted lesson is not hidden");
    assert_eq!(
        hidden[0].rev, 2,
        "a cap hide is a visible change and bumps rev"
    );
    assert_eq!(store.crew_lessons_counts("p1").unwrap(), (50, 0, 1));
}

#[test]
fn migration_104_adds_seen_count_window_days_and_correction_subtype() {
    let versions: Vec<i64> = migrations::MIGRATIONS.iter().map(|(v, _)| *v).collect();
    assert!(versions.windows(2).all(|w| w[1] == w[0] + 1));
    assert!(versions.contains(&104));

    let (_dir, store) = open();
    let fingerprint = "f".repeat(64);
    let mut fp_lesson = lesson(
        "repo",
        Some("p1"),
        "fingerprint",
        "Checks failed twice.",
        Some(&fingerprint),
    );
    fp_lesson.seen_count = Some(2);
    fp_lesson.window_days = Some(60);
    let written = store.write_crew_lesson(fp_lesson).unwrap().unwrap();
    assert_eq!(written.seen_count, Some(2));
    assert_eq!(written.window_days, Some(60));
    assert_eq!(written.correction_subtype, None);

    // Updating seen count updates the live row without bumping rev or adding an audit row.
    store.record_crew_lesson_seen(&fingerprint, 4, 60).unwrap();
    let updated = store.crew_lesson(&written.id).unwrap().unwrap();
    assert_eq!(updated.seen_count, Some(4));
    assert_eq!(updated.window_days, Some(60));
    assert_eq!(updated.rev, 1);
    assert_eq!(actions(&store), ["crew.lesson.learn"]);

    for subtype in ["answer", "override", "finding_edit"] {
        let mut person = lesson("repo", Some("p1"), "person", "Person note.", None);
        person.correction_subtype = Some(subtype.to_owned());
        let saved = store.write_crew_lesson(person).unwrap().unwrap();
        assert_eq!(saved.correction_subtype.as_deref(), Some(subtype));
        assert_eq!(saved.seen_count, None);
        assert_eq!(saved.window_days, None);
    }

    // Table checks refuse invalid subtype or non-positive seen_count / window_days.
    assert!(
        store
            .writer()
            .execute(
                "INSERT INTO crew_lessons
                    (id, scope, project_id, source, text, evidence, correction_subtype, created_at, updated_at)
                 VALUES ('bad-sub', 'repo', 'p1', 'person', 'Text.', '[]', 'other', 't', 't')",
                [],
            )
            .is_err()
    );
    assert!(
        store
            .writer()
            .execute(
                "INSERT INTO crew_lessons
                    (id, scope, project_id, source, text, evidence, seen_count, created_at, updated_at)
                 VALUES ('bad-seen', 'repo', 'p1', 'fingerprint', 'Text.', '[]', 0, 't', 't')",
                [],
            )
            .is_err()
    );
}

#[test]
fn expired_undo_is_hidden_without_writes_until_the_lifecycle_tick() {
    let (_dir, store) = open();
    let fingerprint = "a".repeat(64);
    let written = store
        .write_crew_lesson(lesson(
            "repo",
            Some("p1"),
            "fingerprint",
            "Checks failed before.",
            Some(&fingerprint),
        ))
        .unwrap()
        .unwrap();
    store.delete_crew_lesson(&written.id, 1).unwrap();
    let now = unix_now();
    store
        .writer()
        .execute(
            "UPDATE crew_lessons SET deleted_at = ?1 WHERE id = ?2",
            [&format_unix(now - 60), &written.id],
        )
        .unwrap();

    assert!(
        store
            .crew_lesson_including_deleted(&written.id)
            .unwrap()
            .is_none()
    );
    assert!(store.crew_lesson(&written.id).unwrap().is_none());
    assert!(store.crew_lessons("repo", Some("p1")).unwrap().is_empty());
    assert!(
        store
            .crew_lessons_for_brief("repo", Some("p1"))
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.crew_lessons_counts("p1").unwrap(), (0, 0, 0));
    assert!(store.crew_use_lessons("p1").unwrap());
    assert!(store.crew_group_ready("p1").unwrap().is_empty());
    assert!(store.skill_proposals("p1").unwrap().is_empty());
    assert!(store.skill_proposal("none").unwrap().is_none());
    assert_eq!(actions(&store), ["crew.lesson.learn", "crew.lesson.delete"]);

    store
        .lifecycle_tick(crate::LifecycleRules {
            now,
            idle_seconds: None,
            keep_pull_requests: true,
        })
        .unwrap();
    assert_eq!(
        actions(&store),
        [
            "crew.lesson.learn",
            "crew.lesson.delete",
            "crew.lesson.purge"
        ]
    );
    let forgotten: String = store
        .reader()
        .query_row(
            "SELECT fingerprint FROM crew_lessons_forgotten",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(forgotten, fingerprint);
}
