use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{
    FutureStateBinaryCompatibility, FutureStateDivergenceClass, FutureStateFaultMode,
    FutureStateRehearsalRequest, FutureStateScenarioKind,
};
use tokio::sync::watch;

use crate::crew::fixtures;
use crate::store::{Store, create_rehearsal_baseline, latest_schema_version};
use crate::testing::TempDir;
use crate::{Core, CoreConfig, error::CoreError};

fn open_core(data: &Path) -> Arc<Core> {
    let mut config = CoreConfig::new(data.to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    Arc::new(Core::open(config).unwrap())
}

fn req(
    kind: FutureStateScenarioKind,
    fault_mode: Option<FutureStateFaultMode>,
) -> FutureStateRehearsalRequest {
    FutureStateRehearsalRequest {
        seed: 6076,
        scenario_kind: kind,
        operations: Vec::new(),
        fault_mode,
        source_revision: None,
        target_revision: None,
        max_steps: Some(16),
        budget_ms: Some(30_000),
    }
}

#[test]
fn wal_crash_helper_subprocess() {
    super::run_crash_helper_from_env();
}

#[tokio::test]
async fn real_schema_upgrade_crash_recovers_wal_refuses_downgrade_and_preserves_live_store() {
    let dir = TempDir::new();
    let core = open_core(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "UpgradeCrash", false);
    core.store.trust_project(&project.id, "test").unwrap();
    core.store
        .set_setting("rehearsal.live.sentinel", "untouched")
        .unwrap();

    let (_tx, rx) = watch::channel(false);
    let resp = core
        .crew_futures_run_rehearsal(
            &project.id,
            req(FutureStateScenarioKind::RealSchemaUpgradeCrash, None),
            rx,
        )
        .await
        .unwrap();

    assert!(!resp.cancelled);
    assert!(resp.valid_for_revision);
    assert!(resp.clean_control_passed);
    assert!(resp.crash_recovery_verified);
    assert!(resp.downgrade_refused_before_write);
    assert!(!resp.offline_divergence_detected);
    assert_eq!(resp.aged_record_count, 0);
    assert!(resp.schema_from_version > 0);
    assert!(resp.schema_from_version < resp.schema_to_version);
    assert_eq!(
        resp.schema_to_version,
        u32::try_from(latest_schema_version()).unwrap()
    );
    assert_eq!(
        resp.binary_compatibility_status,
        FutureStateBinaryCompatibility::StoreFixturesOnlyUnverified
    );
    assert!(resp.first_divergent_write.is_none());

    // Live store must remain completely untouched.
    assert_eq!(
        core.store
            .setting("rehearsal.live.sentinel")
            .unwrap()
            .as_deref(),
        Some("untouched")
    );
    for key in [
        "rehearsal.profile_choice",
        "rehearsal.pref.theme",
        "rehearsal.post_upgrade",
        "rehearsal.post_crash",
        "rehearsal.crash_uncommitted",
    ] {
        assert!(
            core.store.setting(key).unwrap().is_none(),
            "live leaked {key}"
        );
    }
    assert!(core.store.execution_profiles().unwrap().is_empty());
    assert!(core.store.list_decisions(&project.id).unwrap().is_empty());
    assert!(
        core.store
            .list_crew_feature_health(&project.id)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn long_lived_aged_state_accumulates_hundreds_of_records_and_refuses_downgrade() {
    let dir = TempDir::new();
    let core = open_core(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "AgedState", false);
    core.store.trust_project(&project.id, "test").unwrap();

    let (_tx, rx) = watch::channel(false);
    let resp = core
        .crew_futures_run_rehearsal(
            &project.id,
            req(FutureStateScenarioKind::LongLivedAgedState, None),
            rx,
        )
        .await
        .unwrap();

    assert!(!resp.cancelled);
    assert!(resp.clean_control_passed);
    assert!(resp.downgrade_refused_before_write);
    assert!(!resp.crash_recovery_verified);
    assert!(!resp.offline_divergence_detected);
    assert!(
        resp.aged_record_count >= 250,
        "expected >= 250 aged records, got {}",
        resp.aged_record_count
    );
    assert_eq!(
        resp.binary_compatibility_status,
        FutureStateBinaryCompatibility::StoreFixturesOnlyUnverified
    );
    assert!(core.store.list_decisions(&project.id).unwrap().is_empty());
    assert!(
        core.store
            .list_crew_feature_health(&project.id)
            .unwrap()
            .is_empty()
    );
    assert!(
        core.store
            .setting("rehearsal.aged.pref.0")
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn offline_reconnect_identifies_exact_first_divergent_write_deterministically() {
    let dir = TempDir::new();
    let core = open_core(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Offline", false);
    core.store.trust_project(&project.id, "test").unwrap();

    let (_tx1, rx1) = watch::channel(false);
    let r1 = core
        .crew_futures_run_rehearsal(
            &project.id,
            req(FutureStateScenarioKind::OfflineReconnect, None),
            rx1,
        )
        .await
        .unwrap();
    let (_tx2, rx2) = watch::channel(false);
    let r2 = core
        .crew_futures_run_rehearsal(
            &project.id,
            req(FutureStateScenarioKind::OfflineReconnect, None),
            rx2,
        )
        .await
        .unwrap();

    assert!(!r1.cancelled && !r2.cancelled);
    assert!(r1.clean_control_passed && r2.clean_control_passed);
    assert!(r1.downgrade_refused_before_write && r2.downgrade_refused_before_write);
    assert!(r1.offline_divergence_detected && r2.offline_divergence_detected);
    assert_eq!(
        r1.binary_compatibility_status,
        FutureStateBinaryCompatibility::StoreFixturesOnlyUnverified
    );
    let d1 = r1
        .first_divergent_write
        .as_ref()
        .expect("divergent write 1");
    let d2 = r2
        .first_divergent_write
        .as_ref()
        .expect("divergent write 2");
    assert_eq!(d1, d2);
    assert_eq!(d1.class, FutureStateDivergenceClass::LostUpdate);
    assert_eq!(r1.minimized_steps, r2.minimized_steps);
    assert!(!r1.minimized_steps.is_empty());

    let (_txc, rxc) = watch::channel(false);
    let clean = core
        .crew_futures_run_rehearsal(
            &project.id,
            req(
                FutureStateScenarioKind::OfflineReconnect,
                Some(FutureStateFaultMode::Clean),
            ),
            rxc,
        )
        .await
        .unwrap();
    assert!(clean.clean_control_passed);
    assert!(clean.downgrade_refused_before_write);
    assert!(!clean.offline_divergence_detected);
    assert!(clean.first_divergent_write.is_none());
    assert!(clean.minimized_steps.is_empty());
}

#[test]
fn rehearsal_baseline_refuses_existing_db_symlinks_sidecars_and_invalid_version() {
    let dir = TempDir::new();
    let db_path = dir.path().join("existing.sqlite3");
    let store = Store::open(&db_path, "test").unwrap();
    drop(store);
    assert!(matches!(
        create_rehearsal_baseline(&db_path, 160),
        Err(CoreError::Invalid(_))
    ));
    let sidecar_db = dir.path().join("with-sidecar.sqlite3");
    std::fs::write(dir.path().join("with-sidecar.sqlite3-wal"), b"wal").unwrap();
    assert!(matches!(
        create_rehearsal_baseline(&sidecar_db, 160),
        Err(CoreError::Invalid(_))
    ));
    #[cfg(unix)]
    {
        let link_db = dir.path().join("symlink.sqlite3");
        std::os::unix::fs::symlink(&db_path, &link_db).unwrap();
        assert!(matches!(
            create_rehearsal_baseline(&link_db, 160),
            Err(CoreError::Invalid(_))
        ));
    }
    let missing_path = dir.path().join("bad-ver.sqlite3");
    assert!(matches!(
        create_rehearsal_baseline(&missing_path, 0),
        Err(CoreError::Invalid(_))
    ));
}

#[test]
fn crash_helper_refuses_outside_temp_missing_sentinel_symlinks_bad_nonce_and_trailing_args() {
    use std::ffi::OsString;
    use std::process::ExitCode;

    use super::real_crash_helper::{parse_crash_helper_args, run_crash_helper_with_nonce};
    use super::simulator::TempRehearsalDir;

    // 1. Trailing or missing argv arguments are rejected.
    let arg = "__orbyn_futures_wal_crash_helper";
    assert!(parse_crash_helper_args([OsString::from("orbynd"), OsString::from("serve")]).is_none());
    assert_eq!(
        parse_crash_helper_args([OsString::from("orbynd"), OsString::from(arg)]),
        Some(Err(ExitCode::from(2)))
    );
    assert_eq!(
        parse_crash_helper_args([
            OsString::from("orbynd"),
            OsString::from(arg),
            OsString::from("/tmp/rehearsal-upgrade.sqlite3"),
            OsString::from("--extra"),
        ]),
        Some(Err(ExitCode::from(2)))
    );

    // 2. Arbitrary regular file outside std::env::temp_dir() is refused.
    let outside = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    assert_eq!(
        run_crash_helper_with_nonce(&outside, Some("nonce")),
        ExitCode::from(2)
    );

    // 3. TempRehearsalDir uses 0o700 on Unix; non-rehearsal parent without prefix is refused.
    let rdir = TempRehearsalDir::new().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(rdir.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
    let bad_parent = TempDir::new();
    let non_rehearsal_db = bad_parent.path().join("rehearsal-upgrade.sqlite3");
    let s = Store::open(&non_rehearsal_db, "t").unwrap();
    s.set_setting("rehearsal.profile_choice", "ok").unwrap();
    drop(s);
    std::fs::write(bad_parent.path().join(".rehearsal-crash-nonce"), "n1").unwrap();
    assert_eq!(
        run_crash_helper_with_nonce(&non_rehearsal_db, Some("n1")),
        ExitCode::from(2)
    );

    // 4. DB inside orbyn-rehearsal-* without sentinel row is refused; symlink & bad nonce refused.
    let valid_db = rdir.path().join("rehearsal-upgrade.sqlite3");
    let store = Store::open(&valid_db, "t").unwrap();
    drop(store);
    std::fs::write(rdir.path().join(".rehearsal-crash-nonce"), "expected-nonce").unwrap();
    assert_eq!(
        run_crash_helper_with_nonce(&valid_db, Some("expected-nonce")),
        ExitCode::from(2)
    );
    let store2 = Store::open(&valid_db, "t2").unwrap();
    store2
        .set_setting("rehearsal.profile_choice", "sentinel")
        .unwrap();
    drop(store2);
    assert_eq!(
        run_crash_helper_with_nonce(&valid_db, None),
        ExitCode::from(2)
    );
    assert_eq!(
        run_crash_helper_with_nonce(&valid_db, Some("wrong-nonce")),
        ExitCode::from(2)
    );
    #[cfg(unix)]
    {
        let link_dir = TempRehearsalDir::new().unwrap();
        std::fs::write(
            link_dir.path().join(".rehearsal-crash-nonce"),
            "expected-nonce",
        )
        .unwrap();
        let link_db = link_dir.path().join("rehearsal-upgrade.sqlite3");
        std::os::unix::fs::symlink(&valid_db, &link_db).unwrap();
        assert_eq!(
            run_crash_helper_with_nonce(&link_db, Some("expected-nonce")),
            ExitCode::from(2)
        );
    }
}
