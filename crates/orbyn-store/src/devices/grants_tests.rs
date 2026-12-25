//! Thread device-grant storage tests (H27): one row per thread and device, and
//! the archive, settle, delete and revoke paths that drop them.

use orbyn_contracts::UpdateThread;

use crate::DeviceGrantFacts;
use crate::tests::{fixture, thread_in};

#[test]
fn a_device_grant_covers_one_thread_and_device_and_archive_drops_it() {
    let f = fixture();
    let project = f.store.thread(&f.thread).unwrap().project_id;
    let other = thread_in(&f.store, &project);
    f.store
        .insert_device_grant(&f.thread, "sim-1", "alpha")
        .unwrap();
    f.store
        .insert_device_grant(&f.thread, "sim-2", "alpha")
        .unwrap();
    f.store
        .insert_device_grant(&other, "sim-1", "beta")
        .unwrap();
    let settled = thread_in(&f.store, &project);
    f.store
        .insert_device_grant(&settled, "sim-9", "alpha")
        .unwrap();
    assert!(f.store.device_grant(&f.thread, "sim-1").unwrap().is_some());
    assert!(f.store.device_grant(&f.thread, "sim-3").unwrap().is_none());
    assert!(f.store.device_grant(&other, "sim-2").unwrap().is_none());
    let done = UpdateThread {
        settled: Some(true),
        ..Default::default()
    };
    f.store.update_thread(&settled, &done, "tester").unwrap();
    assert!(f.store.device_grant(&settled, "sim-9").unwrap().is_none());
    let archived = UpdateThread {
        archived: Some(true),
        ..Default::default()
    };
    f.store
        .update_thread(&f.thread, &archived, "tester")
        .unwrap();
    assert!(f.store.device_grant(&f.thread, "sim-1").unwrap().is_none());
    assert!(f.store.device_grant(&f.thread, "sim-2").unwrap().is_none());
    assert!(
        f.store.device_grant(&other, "sim-1").unwrap().is_some(),
        "archiving one thread leaves another thread's grant alone"
    );
    f.store.delete_thread(&other, "tester").unwrap();
    assert!(f.store.device_grant(&other, "sim-1").unwrap().is_none());
}

#[test]
fn device_grants_revoke_one_thread_device_or_all() {
    let f = fixture();
    let project = f.store.thread(&f.thread).unwrap().project_id;
    let other = thread_in(&f.store, &project);
    f.store
        .insert_device_grant(&f.thread, "sim-1", "alpha")
        .unwrap();
    f.store
        .insert_device_grant(&f.thread, "sim-2", "alpha")
        .unwrap();
    f.store
        .insert_device_grant(&other, "sim-1", "beta")
        .unwrap();
    assert!(
        f.store
            .revoke_device_grant(&f.thread, "sim-1", "tester")
            .unwrap()
    );
    assert!(f.store.device_grant(&f.thread, "sim-1").unwrap().is_none());
    assert!(f.store.device_grant(&f.thread, "sim-2").unwrap().is_some());
    assert!(
        !f.store
            .revoke_device_grant(&f.thread, "sim-1", "tester")
            .unwrap()
    );
    assert_eq!(
        f.store
            .revoke_thread_device_grants(&f.thread, "tester")
            .unwrap(),
        1
    );
    assert!(f.store.device_grant(&other, "sim-1").unwrap().is_some());
    f.store
        .insert_device_grant(&f.thread, "sim-2", "alpha")
        .unwrap();
    assert_eq!(f.store.revoke_all_device_grants("tester").unwrap(), 2);
    assert!(f.store.device_grant(&f.thread, "sim-2").unwrap().is_none());
    assert!(f.store.device_grant(&other, "sim-1").unwrap().is_none());
    let audit = f.store.list_audit(None, 50).unwrap();
    assert!(
        audit
            .iter()
            .filter(|row| row.action == "device.agent.revoke")
            .count()
            >= 4
    );
}

#[test]
fn revoke_grants_for_device_scopes_deletion_to_one_device_across_threads() {
    let f = fixture();
    let project = f.store.thread(&f.thread).unwrap().project_id;
    let other = thread_in(&f.store, &project);
    f.store
        .insert_device_grant(&f.thread, "sim-a", "alpha")
        .unwrap();
    f.store
        .insert_device_grant(&other, "sim-a", "beta")
        .unwrap();
    f.store
        .insert_device_grant(&f.thread, "sim-b", "alpha")
        .unwrap();
    f.store
        .insert_device_grant(&other, "sim-b", "beta")
        .unwrap();

    assert_eq!(
        f.store.revoke_grants_for_device("sim-a", "tester").unwrap(),
        2
    );
    assert!(f.store.device_grant(&f.thread, "sim-a").unwrap().is_none());
    assert!(f.store.device_grant(&other, "sim-a").unwrap().is_none());
    assert!(f.store.device_grant(&f.thread, "sim-b").unwrap().is_some());
    assert!(f.store.device_grant(&other, "sim-b").unwrap().is_some());
    assert_eq!(
        f.store.revoke_grants_for_device("sim-a", "tester").unwrap(),
        0
    );
}

#[test]
fn a_grant_keeps_the_live_facts_and_an_absent_device_loses_it() {
    let f = fixture();
    let project = f.store.thread(&f.thread).unwrap().project_id;
    let other = thread_in(&f.store, &project);
    let facts = DeviceGrantFacts {
        platform: Some("android".into()),
        name: Some("Pixel_8".into()),
        by: Some("lead".into()),
        mode: Some("full".into()),
    };
    f.store
        .insert_device_grant(&other, "android:Gone", "beta")
        .unwrap();
    f.store
        .insert_device_grant_with(&f.thread, "android:Pixel_8", "alpha", &facts)
        .unwrap();
    let grant = f
        .store
        .device_grant(&f.thread, "android:Pixel_8")
        .unwrap()
        .unwrap();
    assert_eq!(grant.platform.as_deref(), Some("android"));
    assert_eq!(grant.name.as_deref(), Some("Pixel_8"));
    assert_eq!(grant.by.as_deref(), Some("lead"));
    assert_eq!(grant.mode.as_deref(), Some("full"));
    let latest = f
        .store
        .latest_device_grant(Some(&project))
        .unwrap()
        .unwrap();
    assert_eq!(latest.device_id, "android:Pixel_8");
    assert_eq!(
        f.store
            .revoke_absent_device_grants(
                &["android:Pixel_8".into()],
                &["android", "ios"],
                "system:device_removed",
            )
            .unwrap(),
        1
    );
    assert!(
        f.store
            .device_grant(&other, "android:Gone")
            .unwrap()
            .is_none()
    );
    assert!(
        f.store
            .device_grant(&f.thread, "android:Pixel_8")
            .unwrap()
            .is_some()
    );
}

#[test]
fn pausing_a_grant_keeps_it_audits_each_change_once_and_a_new_answer_resets_it() {
    let f = fixture();
    f.store
        .insert_device_grant(&f.thread, "sim-1", "alpha")
        .unwrap();
    assert!(
        !f.store
            .device_grant(&f.thread, "sim-1")
            .unwrap()
            .unwrap()
            .paused
    );

    assert!(
        f.store
            .set_device_grant_paused(&f.thread, "sim-1", true, "user")
            .unwrap()
    );
    assert!(
        f.store
            .device_grant(&f.thread, "sim-1")
            .unwrap()
            .unwrap()
            .paused
    );
    // A repeat of the state it is in writes no second row.
    assert!(
        f.store
            .set_device_grant_paused(&f.thread, "sim-1", true, "user")
            .unwrap()
    );
    let rows = |action: &str| {
        f.store
            .list_audit(Some(&f.thread), 100)
            .unwrap()
            .into_iter()
            .filter(|row| row.action == action)
            .count()
    };
    assert_eq!(rows("device.agent.pause"), 1);

    // A new answer to a request replaces the grant and gives the device back.
    f.store
        .insert_device_grant(&f.thread, "sim-1", "alpha")
        .unwrap();
    assert!(
        !f.store
            .device_grant(&f.thread, "sim-1")
            .unwrap()
            .unwrap()
            .paused
    );

    assert!(
        f.store
            .set_device_grant_paused(&f.thread, "sim-1", true, "user")
            .unwrap()
    );
    assert!(
        f.store
            .set_device_grant_paused(&f.thread, "sim-1", false, "user")
            .unwrap()
    );
    assert_eq!(rows("device.agent.resume"), 1);
    assert!(
        !f.store
            .set_device_grant_paused(&f.thread, "sim-none", true, "user")
            .unwrap(),
        "no such grant"
    );
}
