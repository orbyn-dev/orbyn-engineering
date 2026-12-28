#[test]
fn follow_up_uses_only_the_bound_chat_in_its_original_trusted_project() {
    let (f, worker, _, _) = assigned();
    let store = &f.store;
    let source = &f.thread;
    let lead = store.crew_task(TASK).unwrap().unwrap().crew_id;
    let project = store.thread(source).unwrap().project_id;
    let read = || store.crew_follow_up(TASK).unwrap();
    let target = read().unwrap();
    assert_eq!(target.thread_id, *source);
    assert_eq!(target.project_id, project);
    assert_ne!(target.thread_id, lead);
    assert_ne!(target.thread_id, worker);
    let other = store
        .add_project(crate::NewProject {
            path: "/other",
            name: "other",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&other.id, "tester").unwrap();
    store.move_thread(source, &other).unwrap();
    assert!(read().is_none());
    store
        .move_thread(source, &store.project(&project).unwrap())
        .unwrap();
    assert!(read().is_some());
    store
        .writer()
        .execute("UPDATE projects SET trusted=0 WHERE id=?1", [&project])
        .unwrap();
    assert!(read().is_none());
    store.trust_project(&project, "tester").unwrap();
    store
        .writer()
        .execute(
            "UPDATE threads SET archived_at=?1 WHERE id=?2",
            params![now(), source],
        )
        .unwrap();
    assert!(read().is_none());
    store
        .writer()
        .execute(
            "UPDATE crew_plan_steps SET source_thread_id=?1 WHERE task_id=?2",
            params![worker, TASK],
        )
        .unwrap();
    assert!(read().is_none());
}

#[test]
fn follow_up_requires_an_existing_user_chat_for_an_unbound_lead() {
    let (f, worker, _, _) = assigned();
    let store = &f.store;
    let lead = store.crew_task(TASK).unwrap().unwrap().crew_id;
    store
        .writer()
        .execute("DELETE FROM crew_plan_steps WHERE task_id=?1", [TASK])
        .unwrap();
    let read = || store.crew_follow_up(TASK).unwrap();
    assert!(read().is_none());
    admit(store, &lead).unwrap();
    store
        .writer()
        .execute(
            "UPDATE crew_tasks SET created_at=?1 WHERE id=?2",
            params![now(), TASK],
        )
        .unwrap();
    assert_eq!(read().unwrap().thread_id, lead);
    store
        .writer()
        .execute(
            "UPDATE crew_runs SET lead_thread_id=?1 WHERE task_id=?2",
            params![worker, TASK],
        )
        .unwrap();
    assert!(read().is_none());
}
