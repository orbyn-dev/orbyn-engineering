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
            acceptance: None,
            evidence: None,
            depends_on: None,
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
            acceptance: None,
            evidence: None,
            depends_on: None,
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

fn checkpoint(store: &Store, source: &str) -> orbyn_contracts::ContinueSessionPlan {
    let mut plan = draft();
    plan.steps[0].completed = true;
    let saved = store
        .update_session_plan(source, &write(0, Some(plan)))
        .unwrap();
    orbyn_contracts::ContinueSessionPlan {
        plan_id: saved.plan.unwrap().id,
        expected_revision: 1,
    }
}

#[test]
fn continuation_is_atomic_idempotent_and_copies_only_the_accepted_checkpoint() {
    let f = fixture();
    let store = &f.store;
    let request = checkpoint(store, &f.thread);
    store
        .writer()
        .execute(
            "UPDATE threads SET cwd='/private/checkout', worktree_path='/private/checkout',
          worktree_branch='feature', worktree_base='main', engine_session='private-session',
          model='private-model', skill_profile='private-profile' WHERE id=?1",
            [&f.thread],
        )
        .unwrap();
    let source = store.thread(&f.thread).unwrap();
    let history = store.session_plan_history(&f.thread).unwrap();
    let link = std::thread::scope(|scope| {
        let first = scope.spawn(|| store.continue_session_plan(&source, &request).unwrap());
        let second = scope.spawn(|| store.continue_session_plan(&source, &request).unwrap());
        let result = first.join().unwrap();
        assert_eq!(result, second.join().unwrap());
        result
    });
    assert_eq!(store.list_all_threads(&source.project_id).unwrap().len(), 2);
    let target = store.thread(&link.target_thread_id).unwrap();
    assert_eq!(target.project_id, source.project_id);
    assert_eq!(target.engine, source.engine);
    assert_eq!(target.cwd, "/repo");
    assert!(target.worktree.is_none() && target.model.is_none() && target.skill_profile.is_none());
    assert!(target.active_run.is_none() && target.last_run_state.is_none());
    let lifecycle = target.lifecycle.unwrap();
    assert_eq!(
        lifecycle.permission_mode,
        orbyn_contracts::PermissionMode::Supervised
    );
    assert!(lifecycle.parent_thread_id.is_none());
    assert!(store.events_after(&target.id, 0, 100).unwrap().is_empty());
    assert!(
        store
            .session_plan_assignments(&target.id)
            .unwrap()
            .is_empty()
    );
    let state = store.session_plan(&target.id).unwrap();
    assert_eq!(state.revision, 1);
    assert_ne!(link.target_plan_id, request.plan_id);
    let mut expected = history[0].plan.clone().unwrap();
    expected.id.clone_from(&link.target_plan_id);
    assert_eq!(state.plan, Some(expected));
    for id in [&source.id, &target.id] {
        assert_eq!(
            store.session_plan_continuations(id).unwrap(),
            std::slice::from_ref(&link)
        );
    }
    store
        .update_session_plan(&target.id, &write(1, None))
        .unwrap();
    assert_eq!(
        store.continue_session_plan(&source, &request).unwrap(),
        link
    );
    assert!(store.session_plan(&target.id).unwrap().plan.is_none());
    assert_eq!(store.session_plan_history(&source.id).unwrap(), history);
    store.delete_thread(&target.id, "tester").unwrap();
    assert!(
        store
            .session_plan_continuations(&source.id)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        store.continue_session_plan(&source, &request),
        Err(CoreError::SessionPlanConflict)
    ));
    assert_eq!(store.list_all_threads(&source.project_id).unwrap().len(), 1);
}

#[test]
fn continuation_rejects_wrong_identity_changed_engine_and_detached_or_stale_source() {
    let f = fixture();
    let store = &f.store;
    let request = checkpoint(store, &f.thread);
    let mut source = store.thread(&f.thread).unwrap();
    let mut wrong = request.clone();
    wrong.plan_id = new_id();
    assert!(matches!(
        store.continue_session_plan(&source, &wrong),
        Err(CoreError::SessionPlanConflict)
    ));
    source.engine = "different".into();
    assert!(store.continue_session_plan(&source, &request).is_err());
    let source = store.thread(&f.thread).unwrap();
    let plan = store.session_plan(&f.thread).unwrap().plan;
    store
        .update_session_plan(&f.thread, &write(1, plan))
        .unwrap();
    assert!(matches!(
        store.continue_session_plan(&source, &request),
        Err(CoreError::SessionPlanConflict)
    ));
    store
        .update_session_plan(&f.thread, &write(2, None))
        .unwrap();
    assert!(matches!(
        store.continue_session_plan(&source, &request),
        Err(CoreError::SessionPlanConflict)
    ));
    assert_eq!(store.list_all_threads(&source.project_id).unwrap().len(), 1);
}

#[test]
fn moving_a_continuation_hides_both_links_permanently_and_consumes_the_original_request() {
    let f = fixture();
    let store = &f.store;
    let request = checkpoint(store, &f.thread);
    let source = store.thread(&f.thread).unwrap();
    let project = store.project(&source.project_id).unwrap();
    let other = store
        .add_project(NewProject {
            path: "/other",
            name: "other",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let link = store.continue_session_plan(&source, &request).unwrap();
    for destination in [&other, &project] {
        store
            .move_thread(&link.target_thread_id, destination)
            .unwrap();
        assert!(
            store
                .session_plan_continuations(&source.id)
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .session_plan_continuations(&link.target_thread_id)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            store.continue_session_plan(&source, &request),
            Err(CoreError::SessionPlanConflict)
        ));
    }
}

#[test]
fn revoked_project_trust_hides_links_and_blocks_replay_and_new_continuations() {
    let f = fixture();
    let store = &f.store;
    let request = checkpoint(store, &f.thread);
    let source = store.thread(&f.thread).unwrap();
    let link = store.continue_session_plan(&source, &request).unwrap();
    let target = store.thread(&link.target_thread_id).unwrap();
    let follow_up = orbyn_contracts::ContinueSessionPlan {
        plan_id: link.target_plan_id,
        expected_revision: 1,
    };
    store
        .writer()
        .execute(
            "UPDATE projects SET trusted=0 WHERE id=?1",
            [&source.project_id],
        )
        .unwrap();
    for (thread, body) in [(&source, &request), (&target, &follow_up)] {
        assert!(
            store
                .session_plan_continuations(&thread.id)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            store.continue_session_plan(thread, body),
            Err(CoreError::FolderUntrusted)
        ));
    }
    assert_eq!(store.list_all_threads(&source.project_id).unwrap().len(), 2);
}
