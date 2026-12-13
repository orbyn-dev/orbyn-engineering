use super::*;
use crate::store::NewProject;
use crate::store::tests::{fixture, thread_in};
use orbyn_contracts::SessionPlanStep;

fn draft() -> SessionPlan {
    SessionPlan {
        id: String::new(),
        title: "Exports".into(),
        markdown: "Check CSV output".into(),
        constraints: "Use sample data".into(),
        steps: vec![SessionPlanStep {
            id: "csv".into(),
            title: "Check format".into(),
            completed: false,
        }],
    }
}

fn write(expected_revision: u32, plan: Option<SessionPlan>) -> UpdateSessionPlan {
    UpdateSessionPlan {
        expected_revision,
        plan,
    }
}

#[test]
fn history_survives_restart_and_reattachment_uses_a_new_identity() {
    let f = fixture();
    let thread = &f.thread;
    let store = &f.store;
    assert_eq!(
        store.session_plan(thread).unwrap(),
        SessionPlanState {
            revision: 0,
            plan: None
        }
    );
    assert!(store.session_plan_history(thread).unwrap().is_empty());
    let first = store
        .update_session_plan(thread, &write(0, Some(draft())))
        .unwrap();
    let mut edited = first.plan.clone().unwrap();
    assert!(!edited.id.is_empty());
    edited.steps[0].completed = true;
    let second = store
        .update_session_plan(thread, &write(1, Some(edited)))
        .unwrap();
    let detached = store.update_session_plan(thread, &write(2, None)).unwrap();
    assert_eq!(
        detached,
        SessionPlanState {
            revision: 3,
            plan: None
        }
    );
    assert_eq!(store.session_plan(thread).unwrap(), detached);
    let next = store
        .update_session_plan(thread, &write(3, Some(draft())))
        .unwrap();
    assert_ne!(
        next.plan.as_ref().unwrap().id,
        first.plan.as_ref().unwrap().id
    );
    drop(f.store);
    let reopened = Store::open(&f.path, "epoch-b").unwrap();
    assert_eq!(reopened.session_plan(thread).unwrap(), next);
    assert_eq!(
        reopened.session_plan_history(thread).unwrap(),
        [next, detached, second, first]
    );
}

#[test]
fn competing_writers_cannot_both_commit_or_replace_an_attachment_id() {
    let f = fixture();
    let store = &f.store;
    let thread = &f.thread;
    let initial = store
        .update_session_plan(thread, &write(0, Some(draft())))
        .unwrap();
    let mut plan = initial.plan.unwrap();
    assert!(matches!(
        store.update_session_plan(thread, &write(1, Some(draft()))),
        Err(CoreError::SessionPlanConflict)
    ));
    std::thread::scope(|scope| {
        let a = scope.spawn(|| store.update_session_plan(thread, &write(1, Some(plan.clone()))));
        let b = scope.spawn(|| store.update_session_plan(thread, &write(1, None)));
        let results = [a.join().unwrap(), b.join().unwrap()];
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|r| matches!(r, Err(CoreError::SessionPlanConflict)))
                .count(),
            1
        );
    });
    plan.id = "another-plan".into();
    assert!(matches!(
        store.update_session_plan(thread, &write(2, Some(plan))),
        Err(CoreError::SessionPlanConflict)
    ));
    assert_eq!(store.session_plan_history(thread).unwrap().len(), 2);
}

#[test]
fn moves_invalidate_pending_first_attachments_without_creating_visible_history() {
    let f = fixture();
    let store = &f.store;
    let thread = &f.thread;
    let original = store
        .project(&store.thread(thread).unwrap().project_id)
        .unwrap();
    let other = store
        .add_project(NewProject {
            path: "/other",
            name: "other",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();

    store.move_thread(thread, &original).unwrap();
    assert_eq!(store.session_plan(thread).unwrap().revision, 0);
    for (revision, target) in [(1, &other), (2, &original)] {
        store.move_thread(thread, target).unwrap();
        assert_eq!(
            store.session_plan(thread).unwrap(),
            SessionPlanState {
                revision,
                plan: None
            }
        );
        assert!(store.session_plan_history(thread).unwrap().is_empty());
        assert!(matches!(
            store.update_session_plan(thread, &write(revision - 1, Some(draft()))),
            Err(CoreError::SessionPlanConflict)
        ));
    }
    let first = store
        .update_session_plan(thread, &write(2, Some(draft())))
        .unwrap();
    assert_eq!(first.revision, 3);
    assert_eq!(store.session_plan_history(thread).unwrap(), [first]);
}

#[test]
fn removed_projects_keep_history_but_refuse_attach_edit_and_detach() {
    let f = fixture();
    let store = &f.store;
    let project = store.thread(&f.thread).unwrap().project_id;
    let empty = thread_in(store, &project);
    let first = store
        .update_session_plan(&f.thread, &write(0, Some(draft())))
        .unwrap();
    store
        .remove_project_keeping_threads(&project, "user")
        .unwrap();
    for (thread, update) in [
        (&empty, write(0, Some(draft()))),
        (&f.thread, write(1, first.plan.clone())),
        (&f.thread, write(1, None)),
    ] {
        assert!(matches!(
            store.update_session_plan(thread, &update),
            Err(CoreError::ProjectRemoved(_))
        ));
    }
    assert!(store.session_plan_history(&empty).unwrap().is_empty());
    assert_eq!(store.session_plan_history(&f.thread).unwrap(), [first]);
}

#[test]
fn moved_threads_cannot_read_or_overwrite_original_project_plans() {
    let f = fixture();
    let store = &f.store;
    let thread = &f.thread;
    let plan = store
        .update_session_plan(thread, &write(0, Some(draft())))
        .unwrap();
    let project = store.thread(thread).unwrap().project_id;
    let other = thread_in(store, &project);
    assert_eq!(store.session_plan(&other).unwrap().revision, 0);
    assert!(matches!(
        store.update_session_plan(&other, &write(0, plan.plan)),
        Err(CoreError::SessionPlanConflict)
    ));
    let moved = store
        .add_project(NewProject {
            path: "/other",
            name: "other",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let original = store.project(&project).unwrap();
    store.move_thread(thread, &moved).unwrap();
    let detached = SessionPlanState {
        revision: 2,
        plan: None,
    };
    assert_eq!(store.session_plan(thread).unwrap(), detached);
    assert_eq!(store.session_plan_history(thread).unwrap(), [detached]);
    assert!(matches!(
        store.update_session_plan(thread, &write(1, None)),
        Err(CoreError::SessionPlanConflict)
    ));
    let mut other_plan = draft();
    other_plan.title = "Other scope".into();
    store
        .update_session_plan(thread, &write(2, Some(other_plan)))
        .unwrap();
    store.move_thread(thread, &original).unwrap();
    assert_eq!(
        store.session_plan(thread).unwrap(),
        SessionPlanState {
            revision: 4,
            plan: None
        }
    );
    let history = store.session_plan_history(thread).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].revision, 1);
    assert_eq!(history[1].plan.as_ref().unwrap().title, "Exports");
    store
        .writer()
        .execute("DELETE FROM threads WHERE id = ?1", [thread])
        .unwrap();
    let rows: i64 = store
        .reader()
        .query_row("SELECT COUNT(*) FROM session_plan_revisions", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn plan_limits_distinguish_characters_from_bytes_and_reject_duplicate_steps() {
    let mut plan = draft();
    plan.title = "é".repeat(200);
    plan.markdown = "é".repeat(32 * 1024);
    plan.constraints = "é".repeat(1024);
    plan.steps[0].title = "é".repeat(300);
    plan.steps[0].id = "a".repeat(64);
    validate(&plan).unwrap();
    let mut invalid = plan.clone();
    invalid.title.push('x');
    assert!(validate(&invalid).is_err());
    invalid = plan.clone();
    invalid.markdown.push('x');
    assert!(validate(&invalid).is_err());
    invalid = plan.clone();
    invalid.constraints.push('x');
    assert!(validate(&invalid).is_err());
    invalid = plan.clone();
    invalid.steps[0].id.push('x');
    assert!(validate(&invalid).is_err());
    invalid = plan.clone();
    invalid.steps[0].title.push('x');
    assert!(validate(&invalid).is_err());
    plan.steps.push(plan.steps[0].clone());
    assert!(validate(&plan).is_err());
    plan.steps = (0..101)
        .map(|i| SessionPlanStep {
            id: i.to_string(),
            title: "Step".into(),
            completed: false,
        })
        .collect();
    assert!(validate(&plan).is_err());
    plan.steps.pop();
    validate(&plan).unwrap();
}

#[test]
fn overview_shows_only_the_latest_active_root_plans_in_the_requested_project() {
    let f = fixture();
    let store = &f.store;
    let project = store.thread(&f.thread).unwrap().project_id;
    let second = store
        .add_project(NewProject {
            path: "/other",
            name: "other",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let other = thread_in(store, &second.id);
    let child = thread_in(store, &project);
    let scratch = thread_in(store, &project);
    let archived = thread_in(store, &project);
    for thread in [&other, &child, &scratch, &archived] {
        store
            .update_session_plan(thread, &write(0, Some(draft())))
            .unwrap();
    }
    {
        let conn = store.writer();
        conn.execute(
            "UPDATE threads SET parent_thread_id = ?2, relation = 'subagent' WHERE id = ?1",
            params![child, f.thread],
        )
        .unwrap();
        conn.execute("UPDATE threads SET scratch = 1 WHERE id = ?1", [&scratch])
            .unwrap();
        conn.execute(
            "UPDATE threads SET archived_at = ?2 WHERE id = ?1",
            params![archived, now()],
        )
        .unwrap();
    }
    let first = store
        .update_session_plan(&f.thread, &write(0, Some(draft())))
        .unwrap();
    let mut edited = first.plan.unwrap();
    edited.steps[0].completed = true;
    edited.title = "Revised export".into();
    store
        .update_session_plan(&f.thread, &write(1, Some(edited)))
        .unwrap();
    let rows = store.project_session_plans(&project).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].revision, 2);
    assert_eq!(rows[0].title, "Revised export");
    assert_eq!(rows[0].completed_steps, 1);
    assert_eq!(rows[0].total_steps, 1);
    assert_eq!(
        store.project_session_plans(&second.id).unwrap()[0].thread_id,
        other
    );
    store
        .update_session_plan(&f.thread, &write(2, None))
        .unwrap();
    assert!(store.project_session_plans(&project).unwrap().is_empty());
    store
        .writer()
        .execute(
            "UPDATE threads SET parent_thread_id = NULL, relation = NULL WHERE id = ?1",
            [&child],
        )
        .unwrap();
    assert_eq!(
        store.project_session_plans(&project).unwrap()[0].thread_id,
        child
    );
    assert!(matches!(
        store.project_session_plans("missing"),
        Err(CoreError::NotFound(_))
    ));
}
