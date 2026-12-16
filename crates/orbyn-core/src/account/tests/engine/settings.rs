//! Encrypted settings sync across two devices.
use super::*;
use crate::account::DeviceApi as _;

/// Two trusted devices, each running the real worker against its own store. The first sets a
/// value and syncs, so its zone exists when it lets the second in and hands over the zone key.
async fn trusted_pair(dir: &TempDir) -> (Core, Core, Arc<Server>, [SyncHandle; 2]) {
    let (a, b, server, workers, _) = trusted_pair_parts(dir).await;
    (a, b, server, workers)
}

/// As [`trusted_pair`], with the second device's sync half, for a test that makes it send a record
/// the app itself would never make.
async fn trusted_pair_parts(
    dir: &TempDir,
) -> (Core, Core, Arc<Server>, [SyncHandle; 2], Arc<Zones>) {
    let (server, a, b) = pair();
    let (core_a, core_b) = (on(dir, "a"), on(dir, "b"));
    set(&core_a, "preview_appearance", json!("system"));
    a.zones.open().await.unwrap();
    let first = core_a
        .account
        .start_settings_sync(a.zones.clone(), quick())
        .unwrap();
    until(&core_a, online).await;
    let digits = allow(&a, &b).await;
    b.account.finish_approval(NEWCOMER, &digits).await.unwrap();
    // The first device's next pass hands the zone key to the device it just let in.
    a.zones.pull(ZONE).await.unwrap();
    b.zones.open().await.unwrap();
    let seen = b.zones.pull(ZONE).await;
    assert!(
        matches!(&seen, Ok(Some(_))),
        "second device saw {:?} calls {}",
        seen.as_ref().map(|s| s.is_some()),
        server.calls("keychain")
    );
    let second = core_b
        .account
        .start_settings_sync(b.zones.clone(), quick())
        .unwrap();
    until(&core_b, |core| {
        stored(core, "preview_appearance") == json!("system") && online(core)
    })
    .await;
    (core_a, core_b, server, [first, second], b.zones.clone())
}

#[tokio::test]
async fn two_offline_edits_through_the_engine_converge_and_surface_the_loss() {
    let dir = TempDir::new();
    let (a, b, server, workers) = trusted_pair(&dir).await;
    server.set_offline(true);
    set(&a, "preview_appearance", json!("light"));
    let t0 = crate::util::unix_now_ms();
    poll_until(Duration::from_millis(50), || {
        (crate::util::unix_now_ms() > t0).then_some(())
    })
    .await;
    set(&b, "preview_appearance", json!("dark"));
    server.set_offline(false);
    // No live stream here, so a device learns of the other's push when its own pass runs.
    until(&b, |b| {
        stored(b, "preview_appearance") == json!("dark") && online(b)
    })
    .await;
    a.store.account_poke();
    until(&a, |a| {
        stored(a, "preview_appearance") == json!("dark") && online(a)
    })
    .await;
    // The Engine decided the winner; the list is the diff of the queued edit against its result.
    let lost: Vec<_> = a
        .account
        .conflicts()
        .unwrap()
        .into_iter()
        .chain(b.account.conflicts().unwrap())
        .collect();
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(
        (lost[0].kept.clone(), lost[0].lost.clone()),
        (json!("dark"), json!("light"))
    );
    for worker in workers {
        worker.stop().await;
    }
}

#[tokio::test]
async fn a_setting_that_never_syncs_stays_on_its_device_through_the_engine() {
    let dir = TempDir::new();
    let (a, b, _server, workers) = trusted_pair(&dir).await;
    set(&a, "default_permission_mode", json!("supervised"));
    set(&a, "preview_appearance", json!("light"));
    until(&a, online).await;
    b.store.account_poke();
    until(&b, |b| {
        stored(b, "preview_appearance") == json!("light") && online(b)
    })
    .await;
    assert_ne!(stored(&b, "default_permission_mode"), json!("supervised"));
    for worker in workers {
        worker.stop().await;
    }
}

/// A record a peer made without the settings type, carrying every setting the Engine never syncs
/// (the default permission mode and the default engine among them), reaches this device through
/// the real adapter: none of them is applied, kept or queued, and an allowlisted setting sent in
/// the same record is applied, so the pass itself worked.
#[tokio::test]
async fn a_peer_record_with_never_sync_keys_is_refused_on_apply_through_the_engine() {
    let dir = TempDir::new();
    let (a, _b, _server, workers, b_zones) = trusted_pair_parts(&dir).await;
    let keys = super::super::never_sync::engine_refused_catalog_keys();
    assert!(keys.contains(&"default_permission_mode") && keys.contains(&"default_engine"));
    let before_values: Vec<(String, Value)> = keys
        .iter()
        .map(|key| ((*key).to_owned(), stored(&a, key)))
        .collect();
    let before_globals = globals(&a);
    let before_waiting = waiting(&a);
    // Every key, with a value that would pass the value check, so it is the list that refuses it.
    let mut sent: Vec<(String, Value)> = Vec::new();
    for key in &keys {
        let (value, _) = foreign_value(&a, key);
        assert_ne!(stored(&a, key), value, "{key}");
        sent.push(((*key).to_owned(), value));
    }
    sent.push(("preview_appearance".into(), json!("dark")));
    let now = crate::util::unix_now_ms();
    b_zones
        .peer_stage_raw(
            &sent,
            u64::try_from(now + 60_000).unwrap(),
            u64::try_from(now).unwrap(),
        )
        .await
        .unwrap();
    a.store.account_poke();
    until(&a, |a| {
        stored(a, "preview_appearance") == json!("dark") && online(a)
    })
    .await;
    // Only the allowlisted key changed; nothing was queued by applying.
    let mut expected = before_globals;
    expected.insert("pref:preview_appearance".into(), "\"dark\"".into());
    assert_eq!(globals(&a), expected);
    assert_eq!(waiting(&a), before_waiting);
    for (key, value) in &before_values {
        assert_eq!(&stored(&a, key), value, "{key}");
    }
    // And the record this device holds and would upload carries none of them.
    let record = a.store.account_record(ZONE).unwrap();
    for key in &keys {
        assert!(!record.contains_key(*key), "{key}");
    }
    assert!(record.contains_key("preview_appearance"));
    for worker in workers {
        worker.stop().await;
    }
}

/// The smallest engine a thread can be created on: it never runs.
struct Idle;

#[async_trait::async_trait]
impl crate::agents::driver::EngineDriver for Idle {
    fn descriptor(&self) -> crate::agents::driver::EngineDescriptor {
        crate::agents::driver::EngineDescriptor {
            id: "idle".into(),
            name: "Idle".into(),
            tier: orbyn_contracts::EngineTier::Terminal,
            capabilities: orbyn_contracts::EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: false,
                mcp: false,
                sandbox: false,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: orbyn_contracts::PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
    }

    async fn probe(&self) -> crate::agents::driver::EngineProbe {
        crate::agents::driver::EngineProbe {
            path: Some("/bin/sh".into()),
            version: Some("1.0.0".into()),
            ..Default::default()
        }
    }

    async fn start_run(
        &self,
        _spec: crate::agents::driver::RunSpec,
        _events: tokio::sync::mpsc::Sender<crate::agents::driver::EngineEvent>,
    ) -> crate::error::Result<crate::agents::driver::RunHandle> {
        Err(crate::error::CoreError::Invalid("never runs".into()))
    }
}

fn new_thread() -> orbyn_contracts::CreateThread {
    orbyn_contracts::CreateThread {
        project_id: None,
        engine: "idle".into(),
        model: None,
        title: None,
        worktree: None,
        skill_profile: None,
        base_branch: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
        branch_name_seed: None,
    }
}

/// A permissive default permission mode and a default engine, sent by a peer in a record made without the settings type, are
/// received and not applied: this device's own mode and engine stay as they were, a thread started afterwards opens in this
/// device's mode (and in its new one when the person changes it, never in the peer's), and nothing from the record is stored
/// or queued. The values are chosen at run time so a mutation that reads them from the record cannot match by luck.
#[tokio::test]
async fn a_synced_permission_mode_never_becomes_this_devices_default_or_a_new_threads_mode() {
    use orbyn_contracts::PermissionMode;
    let dir = TempDir::new();
    let (a, _b, _server, workers, b_zones) = trusted_pair_parts(&dir).await;
    a.engines.register(Arc::new(Idle));
    a.setup_workspace(orbyn_contracts::WorkspaceSetup {
        url: None,
        adopt_path: Some(
            crate::testing::library(&dir.path().join("lib"))
                .to_string_lossy()
                .into_owned(),
        ),
    })
    .await
    .unwrap();
    // This device's own choices, away from the defaults so a change would show.
    set(&a, "default_permission_mode", json!("auto_edits"));
    set(&a, "default_engine", json!("idle"));
    until(&a, online).await;
    let mine = |core: &Core| {
        (
            stored(core, "default_permission_mode"),
            stored(core, "default_engine"),
        )
    };
    assert_eq!(mine(&a), (json!("auto_edits"), json!("idle")));
    let before = globals(&a);

    let now = crate::util::unix_now_ms();
    b_zones
        .peer_stage_raw(
            &[
                ("default_permission_mode".to_owned(), json!("full_access")),
                ("default_engine".to_owned(), json!("peer-engine")),
                ("preview_appearance".to_owned(), json!("dark")),
            ],
            u64::try_from(now + 60_000).unwrap(),
            u64::try_from(now).unwrap(),
        )
        .await
        .unwrap();
    a.store.account_poke();
    // The pass ran: the allowlisted setting in the same record arrived.
    until(&a, |a| {
        stored(a, "preview_appearance") == json!("dark") && online(a)
    })
    .await;

    // The local mode and engine are unchanged, and nothing was stored or queued for either.
    assert_eq!(mine(&a), (json!("auto_edits"), json!("idle")));
    let mut expected = before;
    expected.insert("pref:preview_appearance".into(), "\"dark\"".into());
    assert_eq!(
        globals(&a),
        expected,
        "something beyond the allowlisted key was stored"
    );
    let record = a.store.account_record(ZONE).unwrap();
    assert!(
        !record.contains_key("default_permission_mode") && !record.contains_key("default_engine")
    );
    assert_eq!(waiting(&a), 0);

    // A thread started now opens in this device's mode, and again after the person changes it.
    let mode = |core: &Core, thread: orbyn_contracts::Thread| {
        core.store
            .thread(&thread.id)
            .unwrap()
            .lifecycle
            .expect("a thread has its lifecycle")
            .permission_mode
    };
    let thread = a.create_thread(new_thread()).await.unwrap();
    assert_eq!(mode(&a, thread), PermissionMode::AutoEdits);
    set(&a, "default_permission_mode", json!("supervised"));
    let later = a.create_thread(new_thread()).await.unwrap();
    let later = mode(&a, later);
    assert_eq!(later, PermissionMode::Supervised);
    assert_ne!(later, PermissionMode::FullAccess);
    for worker in workers {
        worker.stop().await;
    }
}
