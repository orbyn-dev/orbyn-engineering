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
