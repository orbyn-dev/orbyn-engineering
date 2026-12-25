//! Cross-project session filtering, family validation and permission rechecks.

#[test]
fn explorer_keeps_shared_session_candidates_and_skips_idle_outsiders() {
    let f = super::fixture();
    let store = &f.store;
    let project = store.thread(&f.thread).unwrap().project_id;
    let active = super::thread_in(store, &project);
    let console = super::thread_in(store, &project);
    super::admit(store, &active).unwrap();
    let rows = store
        .explorer_threads("other", std::slice::from_ref(&console))
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .any(|t| t.id == active && t.active_run.is_some())
    );
    assert!(rows.iter().any(|t| t.id == console));
    assert_eq!(store.explorer_threads(&project, &[]).unwrap().len(), 3);
    assert!(!store.project_has_threads("other").unwrap());
    store
        .writer()
        .execute("UPDATE threads SET archived_at = 'then'", [])
        .unwrap();
    assert!(store.project_has_threads(&project).unwrap());
    assert!(
        store
            .explorer_threads(&project, &[console])
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.list_threads(Some(&project), true).unwrap().len(), 3);
}

#[test]
fn family_distinguishes_missing_threads_from_cycles() {
    let f = super::fixture();
    assert!(matches!(
        f.store.thread_family("missing"),
        Err(crate::CoreError::NotFound(_))
    ));
    f.store
        .writer()
        .execute("UPDATE threads SET parent_thread_id = id", [])
        .unwrap();
    assert!(matches!(
        f.store.thread_family(&f.thread),
        Err(crate::CoreError::Invalid(_))
    ));
}

#[test]
fn permission_recheck_sees_a_lowered_mode_even_with_a_previous_snapshot() {
    use orbyn_contracts::{PermissionMode, UpdateThread};
    let f = super::fixture();
    let set = |mode| {
        f.store
            .update_thread(
                &f.thread,
                &UpdateThread {
                    permission_mode: Some(mode),
                    ..Default::default()
                },
                "user",
            )
            .unwrap()
    };
    let previous = set(PermissionMode::Auto);
    set(PermissionMode::Supervised);
    let wanted = previous.lifecycle.unwrap().permission_mode;
    let current = f.store.thread_permission_mode(&f.thread).unwrap();
    assert!(wanted.looser_than(current));
    let patch = UpdateThread {
        permission_mode: Some(wanted),
        title: Some("Stale request".into()),
        ..Default::default()
    };
    assert!(matches!(
        f.store
            .update_thread_if_mode(&f.thread, &patch, "user", Some(wanted)),
        Err(crate::CoreError::Stale(_))
    ));
    assert_eq!(f.store.thread_permission_mode(&f.thread).unwrap(), current);
    assert_ne!(f.store.thread(&f.thread).unwrap().title, "Stale request");
    f.store
        .update_thread_if_mode(&f.thread, &patch, "user", Some(current))
        .unwrap();
    assert_eq!(f.store.thread_permission_mode(&f.thread).unwrap(), wanted);
    assert!(matches!(
        f.store.thread_permission_mode("missing"),
        Err(crate::CoreError::NotFound(_))
    ));
}
