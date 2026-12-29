use std::path::Path;
use std::sync::Arc;

use orbyn_crew::futures::simulator::{
    DivergenceClass, ProfileVersion, SimOperation, SimScenario, StepOutcome, StorageFaultMode,
};
use tokio::sync::watch;

use super::simulator::{DisposableProfileRehearsalReport, DisposableProfileRehearsalRequest};
use crate::crew::fixtures;
use crate::testing::TempDir;
use crate::{Core, CoreConfig, error::CoreError, error::Result};

fn open_core(data: &Path, crew_preview: bool) -> Arc<Core> {
    let mut config = CoreConfig::new(data.to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = crew_preview;
    config.crew_confine_workers = false;
    Arc::new(Core::open(config).unwrap())
}

fn trusted_core(dir: &Path, name: &str) -> (Arc<Core>, String) {
    let core = open_core(dir, true);
    let project = fixtures::project(&core, &dir.to_string_lossy(), name, false);
    core.store.trust_project(&project.id, "test").unwrap();
    (core, project.id)
}

fn pilot_req(rev: &str, mode: StorageFaultMode) -> DisposableProfileRehearsalRequest {
    use SimOperation::*;
    DisposableProfileRehearsalRequest {
        source_revision: rev.into(),
        fault_mode: mode,
        scenario: SimScenario {
            name: "pilot".into(),
            seed: 6020,
            operations: vec![
                SeedProfile {
                    version: ProfileVersion::v1(),
                    choice: "alpha".into(),
                },
                Upgrade {
                    to_version: ProfileVersion::v2(),
                },
                SaveChoice {
                    choice: "beta".into(),
                    generation: 2,
                },
                InterruptWrite {
                    pending_choice: "gamma".into(),
                },
                Reopen {
                    as_version: ProfileVersion::v1(),
                },
                Reopen {
                    as_version: ProfileVersion::v2(),
                },
            ],
        },
    }
}

async fn run(
    core: &Core,
    pid: &str,
    rev: &str,
    mode: StorageFaultMode,
    rx: watch::Receiver<bool>,
) -> Result<DisposableProfileRehearsalReport> {
    core.rehearse_disposable_profile_migration(pid, pilot_req(rev, mode), rx)
        .await
}

fn assert_clean_isolation(report: &DisposableProfileRehearsalReport, core: &Core) {
    assert!(!report.disposable_db_path.exists());
    assert!(!report.disposable_db_path.parent().unwrap().exists());
    assert!(core.store.execution_profiles().unwrap().is_empty());
    assert!(
        core.store
            .setting("rehearsal.profile_choice")
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn disposable_sqlite_pilot_upgrades_rolls_back_interrupt_and_refuses_downgrade() {
    let dir = TempDir::new();
    let (core, pid) = trusted_core(dir.path(), "Pilot");
    let (_tx, rx) = watch::channel(false);
    let r = run(&core, &pid, "rev-001", StorageFaultMode::Clean, rx)
        .await
        .unwrap();

    assert!(!r.cancelled && r.downgrade_refused_fail_closed);
    assert!(r.simulation.first_divergent_write.is_none() && r.minimized_scenario.is_none());
    assert_eq!(r.final_durable_choice.as_deref(), Some("beta"));
    assert!(r.final_schema_version > 0 && r.durable_steps.len() == 6);
    assert_eq!(r.durable_steps[0].durable_choice.as_deref(), Some("alpha"));
    assert_eq!(r.durable_steps[2].durable_choice.as_deref(), Some("beta"));
    assert_eq!(r.durable_steps[3].outcome, StepOutcome::RolledBackInterrupt);
    assert_eq!(r.durable_steps[3].durable_choice.as_deref(), Some("beta"));
    assert_eq!(r.durable_steps[4].outcome, StepOutcome::RefusedDowngrade);
    assert_eq!(r.durable_steps[4].durable_choice.as_deref(), Some("beta"));
    assert_eq!(r.durable_steps[5].durable_choice.as_deref(), Some("beta"));
    assert_clean_isolation(&r, &core);
    assert_eq!(core.store.list_projects().unwrap().len(), 1);
}

#[tokio::test]
async fn seeded_lost_update_is_deterministic_and_minimizes_consistently() {
    let dir = TempDir::new();
    let (core, pid) = trusted_core(dir.path(), "Fault");
    let (_t1, rx1) = watch::channel(false);
    let (_t2, rx2) = watch::channel(false);
    let f = |rx| {
        run(
            &core,
            &pid,
            "rev-f",
            StorageFaultMode::LostUpdateOnInterrupt,
            rx,
        )
    };
    let (r1, r2) = (f(rx1).await.unwrap(), f(rx2).await.unwrap());

    let d1 = r1.simulation.first_divergent_write.as_ref().unwrap();
    let d2 = r2.simulation.first_divergent_write.as_ref().unwrap();
    assert_eq!(d1, d2);
    assert_eq!((d1.class, d1.step_index), (DivergenceClass::LostUpdate, 3));
    assert_eq!(r1.minimized_scenario, r2.minimized_scenario);
    assert_eq!(r1.minimized_scenario.as_ref().unwrap().operations.len(), 2);
}

#[tokio::test]
async fn cancellation_stops_cleanly_and_removes_disposable_dir_without_live_writes() {
    let dir = TempDir::new();
    let (core, pid) = trusted_core(dir.path(), "Cancel");
    let (_tx_pre, rx_pre) = watch::channel(true);
    let pre = run(&core, &pid, "rev-c", StorageFaultMode::Clean, rx_pre)
        .await
        .unwrap();
    assert!(pre.cancelled && pre.durable_steps.is_empty());
    assert_clean_isolation(&pre, &core);

    let (tx_drop, rx_drop) = watch::channel(false);
    drop(tx_drop);
    let dropped = run(&core, &pid, "rev-c", StorageFaultMode::Clean, rx_drop)
        .await
        .unwrap();
    assert!(dropped.cancelled && dropped.durable_steps.is_empty());
    assert_clean_isolation(&dropped, &core);

    let (tx_mid, rx_mid) = watch::channel(false);
    let task = tokio::spawn(async move {
        tokio::task::yield_now().await;
        let _ = tx_mid.send(true);
    });
    let mid = run(&core, &pid, "rev-c", StorageFaultMode::Clean, rx_mid)
        .await
        .unwrap();
    task.await.unwrap();
    assert!(mid.cancelled && mid.durable_steps.len() < 6);
    assert_clean_isolation(&mid, &core);
}

#[tokio::test]
async fn revision_change_invalidates_report_and_gates_enforce_preview_and_trust() {
    let dir = TempDir::new();
    let core = open_core(dir.path(), true);
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Gate", false);

    let (_tx, rx) = watch::channel(false);
    let untrusted = run(&core, &project.id, "rev-a", StorageFaultMode::Clean, rx).await;
    assert!(matches!(untrusted, Err(CoreError::FolderUntrusted)));

    core.store.trust_project(&project.id, "test").unwrap();
    let (_tx2, rx2) = watch::channel(false);
    let report = run(&core, &project.id, "rev-a", StorageFaultMode::Clean, rx2)
        .await
        .unwrap();
    assert!(!report.is_stale_for_revision("rev-a"));
    assert!(report.is_stale_for_revision("rev-b"));

    let preview_off = open_core(&dir.path().join("off"), false);
    let p2 = fixtures::project(&preview_off, &dir.path().to_string_lossy(), "Off", false);
    preview_off.store.trust_project(&p2.id, "test").unwrap();
    let (_tx3, rx3) = watch::channel(false);
    let gated = run(&preview_off, &p2.id, "rev-a", StorageFaultMode::Clean, rx3).await;
    assert!(matches!(gated, Err(CoreError::NotFound(_))));
}
