use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{
    FutureStateDivergenceClass, FutureStateFaultMode, FutureStateOperation,
    FutureStateProfileVersion, FutureStateRehearsalRequest, FutureStateScenarioKind,
};
use tokio::sync::watch;

use super::{is_rehearsal_evidence_current, plan_migration_rehearsal_trigger};
use crate::crew::fixtures;
use crate::testing::TempDir;
use crate::{Core, CoreConfig, error::CoreError};

fn open_core(data: &Path, crew_preview: bool) -> Arc<Core> {
    let mut config = CoreConfig::new(data.to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = crew_preview;
    config.crew_confine_workers = false;
    Arc::new(Core::open(config).unwrap())
}

fn default_req(kind: FutureStateScenarioKind) -> FutureStateRehearsalRequest {
    FutureStateRehearsalRequest {
        seed: 6020,
        scenario_kind: kind,
        operations: Vec::new(),
        fault_mode: None,
        source_revision: None,
        target_revision: None,
        max_steps: Some(12),
        budget_ms: Some(30_000),
    }
}

#[tokio::test]
async fn rehearsal_runs_on_disposable_sqlite_and_enforces_preview_trust_and_project_gates() {
    let dir = TempDir::new();
    let off = open_core(&dir.path().join("off"), false);
    let off_proj = fixtures::project(&off, &dir.path().to_string_lossy(), "Off", false);
    off.store.trust_project(&off_proj.id, "test").unwrap();
    let (_tx1, rx1) = watch::channel(false);
    let gated = off
        .crew_futures_run_rehearsal(
            &off_proj.id,
            default_req(FutureStateScenarioKind::ProfileMigration),
            rx1,
        )
        .await;
    assert!(matches!(gated, Err(CoreError::NotFound(_))));

    let core = open_core(&dir.path().join("on"), true);
    let (_tx2, rx2) = watch::channel(false);
    let missing = core
        .crew_futures_run_rehearsal(
            "missing-project-id",
            default_req(FutureStateScenarioKind::ProfileMigration),
            rx2,
        )
        .await;
    assert!(matches!(missing, Err(CoreError::NotFound(_))));

    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "On", false);
    let (_tx_untrusted, rx_untrusted) = watch::channel(false);
    let untrusted = core
        .crew_futures_run_rehearsal(
            &project.id,
            default_req(FutureStateScenarioKind::ProfileMigration),
            rx_untrusted,
        )
        .await;
    assert!(matches!(untrusted, Err(CoreError::FolderUntrusted)));

    core.store.trust_project(&project.id, "test").unwrap();
    let (_tx3, rx3) = watch::channel(false);
    let resp = core
        .crew_futures_run_rehearsal(
            &project.id,
            default_req(FutureStateScenarioKind::ProfileMigration),
            rx3,
        )
        .await
        .unwrap();

    assert!(!resp.cancelled);
    assert!(resp.valid_for_revision);
    assert!(resp.clean_control_passed);
    assert!(resp.downgrade_refused_before_write);
    assert!(resp.first_divergent_write.is_none());
    assert!(resp.minimized_steps.is_empty());
    assert_eq!(resp.revision, "synthetic-v1");
    assert!(core.store.execution_profiles().unwrap().is_empty());
    assert!(
        core.store
            .setting("rehearsal.profile_choice")
            .unwrap()
            .is_none()
    );

    let mut blank_rev = default_req(FutureStateScenarioKind::ProfileMigration);
    blank_rev.target_revision = Some("   ".into());
    let (_tx_blank, rx_blank) = watch::channel(false);
    let blank_resp = core
        .crew_futures_run_rehearsal(&project.id, blank_rev, rx_blank)
        .await
        .unwrap();
    assert_eq!(blank_resp.revision, "synthetic-v1");
    assert!(!blank_resp.valid_for_revision);
}

#[tokio::test]
async fn rehearsal_minimizes_seeded_faults_and_respects_cancellation_and_validation() {
    let dir = TempDir::new();
    let core = open_core(dir.path(), true);
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Fault", false);
    core.store.trust_project(&project.id, "test").unwrap();

    let mut req = default_req(FutureStateScenarioKind::ProfileMigration);
    req.fault_mode = Some(FutureStateFaultMode::LostUpdateOnInterrupt);
    let (_tx, rx) = watch::channel(false);
    let fault = core
        .crew_futures_run_rehearsal(&project.id, req.clone(), rx)
        .await
        .unwrap();
    assert!(!fault.cancelled);
    assert!(fault.clean_control_passed);
    let div = fault.first_divergent_write.expect("expected divergence");
    assert_eq!(div.class, FutureStateDivergenceClass::LostUpdate);
    assert_eq!(fault.minimized_steps.len(), 2);

    let (_tx_c, rx_c) = watch::channel(true);
    let cancelled = core
        .crew_futures_run_rehearsal(&project.id, req, rx_c)
        .await
        .unwrap();
    assert!(cancelled.cancelled);
    assert!(!cancelled.valid_for_revision);
    assert!(!cancelled.clean_control_passed);
    assert!(cancelled.first_divergent_write.is_none());
    assert!(cancelled.minimized_steps.is_empty());

    let seed_op = FutureStateOperation::SeedProfile {
        version: FutureStateProfileVersion {
            version: 1,
            min_compatible_version: 1,
        },
        choice: "alpha".into(),
    };
    for invalid in [
        FutureStateRehearsalRequest {
            seed: 1,
            scenario_kind: FutureStateScenarioKind::CustomOperations,
            operations: Vec::new(),
            fault_mode: None,
            source_revision: None,
            target_revision: None,
            max_steps: None,
            budget_ms: None,
        },
        FutureStateRehearsalRequest {
            seed: 1,
            scenario_kind: FutureStateScenarioKind::ProfileMigration,
            operations: vec![seed_op.clone()],
            fault_mode: None,
            source_revision: None,
            target_revision: None,
            max_steps: None,
            budget_ms: None,
        },
        FutureStateRehearsalRequest {
            seed: 1,
            scenario_kind: FutureStateScenarioKind::CustomOperations,
            operations: vec![seed_op.clone(); 257],
            fault_mode: None,
            source_revision: None,
            target_revision: None,
            max_steps: None,
            budget_ms: None,
        },
    ] {
        let (_tx_i, rx_i) = watch::channel(false);
        assert!(matches!(
            core.crew_futures_run_rehearsal(&project.id, invalid, rx_i)
                .await,
            Err(CoreError::Invalid(_))
        ));
    }

    let custom = FutureStateRehearsalRequest {
        seed: 7,
        scenario_kind: FutureStateScenarioKind::CustomOperations,
        operations: vec![seed_op],
        fault_mode: None,
        source_revision: None,
        target_revision: None,
        max_steps: Some(4),
        budget_ms: Some(30_000),
    };
    let (_tx_custom, rx_custom) = watch::channel(false);
    let custom_resp = core
        .crew_futures_run_rehearsal(&project.id, custom, rx_custom)
        .await
        .unwrap();
    assert!(custom_resp.clean_control_passed);
    assert!(!custom_resp.cancelled);
}

#[tokio::test]
async fn rehearsal_stamps_git_revision_and_invalidates_when_project_revision_changes() {
    let dir = TempDir::new();
    let repo = TempDir::new();
    fixtures::git(repo.path(), &["init", "-q"]);
    fixtures::git(repo.path(), &["commit", "--allow-empty", "-m", "rev-1"]);
    let core = open_core(dir.path(), true);
    let project = fixtures::project(&core, &repo.path().to_string_lossy(), "Git", true);
    core.store.trust_project(&project.id, "test").unwrap();

    let (_tx1, rx1) = watch::channel(false);
    let r1 = core
        .crew_futures_run_rehearsal(
            &project.id,
            default_req(FutureStateScenarioKind::ProfileMigration),
            rx1,
        )
        .await
        .unwrap();
    assert!(r1.valid_for_revision);
    assert!(is_rehearsal_evidence_current(&r1.revision, &r1.revision));

    fixtures::git(repo.path(), &["commit", "--allow-empty", "-m", "rev-2"]);
    let mut stale_req = default_req(FutureStateScenarioKind::ProfileMigration);
    stale_req.target_revision = Some(r1.revision.clone());
    let (_tx2, rx2) = watch::channel(false);
    let r2 = core
        .crew_futures_run_rehearsal(&project.id, stale_req, rx2)
        .await
        .unwrap();
    assert_ne!(r2.revision, r1.revision);
    assert!(!is_rehearsal_evidence_current(&r1.revision, &r2.revision));
    assert!(!r2.valid_for_revision);

    let mut fresh_req = default_req(FutureStateScenarioKind::ProfileMigration);
    fresh_req.target_revision = Some(r2.revision.clone());
    let (_tx3, rx3) = watch::channel(false);
    let r3 = core
        .crew_futures_run_rehearsal(&project.id, fresh_req, rx3)
        .await
        .unwrap();
    assert_eq!(r3.revision, r2.revision);
    assert!(r3.valid_for_revision);
    assert!(!is_rehearsal_evidence_current("", &r2.revision));
}

#[test]
fn autonomous_trigger_adapter_matches_migration_and_persistence_paths_only() {
    assert!(plan_migration_rehearsal_trigger(&[], "rev-1").is_none());
    assert!(
        plan_migration_rehearsal_trigger(
            &[
                "README.md",
                "docs/schema.md",
                "docs/migrations/001.md",
                "crates/orbyn-core/docs/recovery.txt",
                "web/src/components/App.tsx",
                "web/src/components/ProfileCard.tsx",
                "crates/orbyn-voice/src/audio.rs",
            ],
            "rev-1",
        )
        .is_none()
    );

    for matching in [
        "crates/orbyn-store/src/lib.rs",
        "crates/orbyn-store/migrations/0042_future.sql",
        "crates/orbyn-core/src/crew/ops/rollback_rehearsal.rs",
        "crates/orbyn-core/src/profiles/mod.rs",
        "db/schema.sql",
        "crates/orbyn-core/src/crew/task_lifecycle/recover.rs",
        "crates/orbyn-core/src/persistence/cache.rs",
        "crates/orbyn-core/src/persist.rs",
        "crates/orbyn-core/src/compatibility/check.rs",
    ] {
        let planned = plan_migration_rehearsal_trigger(&[matching], "rev-abc").unwrap();
        assert!(planned.seed < (1u64 << 53));
        assert_eq!(planned.source_revision.as_deref(), Some("rev-abc"));
        assert_eq!(
            planned.scenario_kind,
            FutureStateScenarioKind::ProfileMigration
        );
        assert_eq!(planned.max_steps, Some(16));
        assert_eq!(planned.budget_ms, Some(10_000));
    }

    let a = plan_migration_rehearsal_trigger(
        &["migrations/001.sql", "crates/orbyn-store/src/lib.rs"],
        "rev-1",
    )
    .unwrap();
    let b = plan_migration_rehearsal_trigger(
        &["crates\\orbyn-store\\src\\lib.rs", "migrations/001.sql"],
        "rev-1",
    )
    .unwrap();
    assert_eq!(a, b);
}
