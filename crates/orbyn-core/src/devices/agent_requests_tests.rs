use crate::app::CoreConfig;
use crate::store::{NewProject, NewThread};
use crate::testing::TempDir;

#[test]
fn revoke_agent_device_grants_with_device_only_leaves_other_devices_intact() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    let mut config = CoreConfig::new(data, "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    let core = crate::app::Core::open(config).unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: &work.to_string_lossy(),
            name: "p",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let mk_thread = |title: &str| {
        core.store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: title.into(),
                engine: "claude".into(),
                model: None,
                cwd: work.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap()
    };
    let thread_1 = mk_thread("t1");
    let thread_2 = mk_thread("t2");

    core.store
        .insert_device_grant(&thread_1.id, "android:DeviceA", "claude")
        .unwrap();
    core.store
        .insert_device_grant(&thread_2.id, "android:DeviceA", "claude")
        .unwrap();
    core.store
        .insert_device_grant(&thread_1.id, "android:DeviceB", "claude")
        .unwrap();
    core.store
        .insert_device_grant(&thread_2.id, "android:DeviceB", "claude")
        .unwrap();

    // Device-only revoke `(None, Some(device_a))` must revoke ONLY device_a across threads
    // and must NOT fall through to `revoke_all_device_grants`.
    let removed = core
        .revoke_agent_device_grants(None, Some("android:DeviceA"), "user")
        .unwrap();
    assert_eq!(removed, 2);
    assert!(
        core.store
            .device_grant(&thread_1.id, "android:DeviceA")
            .unwrap()
            .is_none()
    );
    assert!(
        core.store
            .device_grant(&thread_2.id, "android:DeviceA")
            .unwrap()
            .is_none()
    );
    assert!(
        core.store
            .device_grant(&thread_1.id, "android:DeviceB")
            .unwrap()
            .is_some(),
        "device_b grant on thread_1 must remain intact"
    );
    assert!(
        core.store
            .device_grant(&thread_2.id, "android:DeviceB")
            .unwrap()
            .is_some(),
        "device_b grant on thread_2 must remain intact"
    );

    // `(None, None)` still revokes all remaining grants.
    assert_eq!(
        core.revoke_agent_device_grants(None, None, "user").unwrap(),
        2
    );
    assert!(
        core.store
            .device_grant(&thread_1.id, "android:DeviceB")
            .unwrap()
            .is_none()
    );
    assert!(
        core.store
            .device_grant(&thread_2.id, "android:DeviceB")
            .unwrap()
            .is_none()
    );
}
