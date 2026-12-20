use serde_json::json;

use super::open;

#[test]
fn scheduled_task_delete_and_token_rotation_audit_atomically() {
    let (_dir, store, project) = open();
    let task: orbyn_contracts::ScheduledTask = serde_json::from_value(json!({
        "id": "hook-1", "project_id": project, "thread_id": null, "name": "Hook",
        "prompt": "go", "engine": "codex", "schedule": {"kind": "webhook"},
        "enabled": true, "created_at": crate::util::now(), "last_status": "never"
    }))
    .unwrap();
    store
        .save_task_with_target(&task, None, None, None)
        .unwrap();

    assert!(matches!(
        store.delete_task_audited("nonexistent", "alice"),
        Err(crate::error::CoreError::NotFound(_))
    ));
    assert!(
        store
            .list_audit_by_action("task.delete", None, 10)
            .unwrap()
            .is_empty()
    );

    assert!(matches!(
        store.set_task_token_audited("nonexistent", "digest-missing", "alice"),
        Err(crate::error::CoreError::NotFound(_))
    ));
    assert!(
        store
            .list_audit_by_action("task.rotate_token", None, 10)
            .unwrap()
            .is_empty()
    );

    store
        .set_task_token_audited(&task.id, "digest-1", "alice")
        .unwrap();
    assert_eq!(
        store.task_keys(&task.id).unwrap().0.as_deref(),
        Some("digest-1")
    );
    let rotations = store
        .list_audit_by_action("task.rotate_token", None, 10)
        .unwrap();
    assert_eq!(rotations.len(), 1);
    assert_eq!(rotations[0].actor, "alice");
    assert_eq!(rotations[0].target, task.id);
    assert_eq!(rotations[0].source, "user");

    store.delete_task_audited(&task.id, "bob").unwrap();
    let deletes = store.list_audit_by_action("task.delete", None, 10).unwrap();
    assert_eq!(deletes.len(), 1);
    assert_eq!(deletes[0].actor, "bob");
    assert_eq!(deletes[0].target, task.id);
    assert_eq!(deletes[0].source, "user");

    assert!(matches!(
        store.set_task_token_audited(&task.id, "digest-2", "alice"),
        Err(crate::error::CoreError::NotFound(_))
    ));
    assert!(matches!(
        store.delete_task_audited(&task.id, "bob"),
        Err(crate::error::CoreError::NotFound(_))
    ));
    assert_eq!(
        store
            .list_audit_by_action("task.rotate_token", None, 10)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        store
            .list_audit_by_action("task.delete", None, 10)
            .unwrap()
            .len(),
        1
    );
}
