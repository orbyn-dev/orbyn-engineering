//! Kernel query tests for `crew.maintenance.read.v1`: lazy registration, opt-in default,
//! byte-identical parity, trust/preview/not-found refusals, fallback on failure/shutdown,
//! and non-interference with sibling pilot queries.

use orbyn_contracts::{CrewFeatureHealth, RegisterFeatureHealthRequest};

use super::kernel::{
    MAINTENANCE_PLUGIN, MaintenanceQuery, MaintenanceReader, QUERY_KEY, load_features,
    register_kernel, register_kernel_with_loader,
};
use crate::app::{Core, CoreConfig};
use crate::conversation::plan_kernel::PlanQuery;
use crate::crew::briefing::kernel::BriefingQuery;
use crate::crew::fixtures;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    AvailabilityState, CallCancel, CancelToken, HOST_API, Outcome, ReadQuery, Registry,
    RegistryBuilder, ScopeKind,
};

fn open_with(reads: Option<&[&str]>, preview: bool) -> (Core, crate::testing::TempDir) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = preview;
    cfg.crew_confine_workers = false;
    if let Some(keys) = reads {
        cfg.kernel_reads = keys.iter().map(|k| (*k).to_owned()).collect();
    }
    (Core::open(cfg).unwrap(), dir)
}

fn state<Q: ReadQuery>(core: &Core) -> AvailabilityState {
    core.kernel.read_availability::<Q>().state
}

fn seed_all_states(core: &Core, dir: &crate::testing::TempDir) -> String {
    let project = fixtures::project(core, &dir.path().to_string_lossy(), "MaintKernel", false);
    core.store.trust_project(&project.id, "test").unwrap();
    let reg = |key: &str, rev: Option<&str>, uri: Option<&str>| {
        let req = RegisterFeatureHealthRequest {
            feature_key: key.into(),
            title: format!("Feature {key}"),
            bound_decision_ids: vec![],
            bound_check_ids: vec![format!("check-{key}")],
            bound_paths: vec![format!("src/{key}")],
            bound_design_frames: vec![],
            verified_revision: rev.map(str::to_owned),
            watcher_enabled: Some(true),
            evidence_uri: uri.map(str::to_owned),
        };
        core.register_feature_health(&project.id, req).unwrap()
    };
    let reval = |id: &str, pass: bool, uri: &str| {
        core.record_feature_revalidation(&project.id, id, "rev-2", pass, Some(uri))
            .unwrap();
    };
    reg("verified", Some("rev-1"), Some("artifact://v1"));
    reg("at-risk", None, None);
    let inv = reg("invalidated", Some("rev-1"), Some("artifact://i1"));
    reval(&inv.id, false, "artifact://fail");
    let rest = reg("restored", Some("rev-1"), Some("artifact://r1"));
    reval(&rest.id, true, "artifact://pass");
    let dis = reg("disabled", Some("rev-1"), Some("artifact://d1"));
    core.set_feature_watcher_enabled(&project.id, &dis.id, false)
        .unwrap();
    project.id
}

fn installed_registry(install: impl FnOnce(&mut RegistryBuilder)) -> Registry {
    let mut builder = RegistryBuilder::new();
    install(&mut builder);
    builder.build().unwrap()
}

fn failing_loader(_: &MaintenanceReader<'_>, _: CallCancel<'_>) -> Result<Vec<CrewFeatureHealth>> {
    Err(CoreError::Internal("injected maintenance failure".into()))
}

fn untrust_before_read(
    reader: &MaintenanceReader<'_>,
    _: CallCancel<'_>,
) -> Result<Vec<CrewFeatureHealth>> {
    reader.untrust_for_test();
    let _ = reader.features()?;
    unreachable!("store read must refuse after mid-query trust revocation")
}

#[test]
fn lazy_registration_and_opt_in_default_stay_on_original() {
    let reg = installed_registry(|b| register_kernel(b).unwrap());
    let plugin = &reg.plugins()[0];
    assert_eq!(plugin.descriptor.id, MAINTENANCE_PLUGIN.id);
    assert_eq!(plugin.descriptor.version, "1.0.0");
    assert_eq!(plugin.descriptor.provides, QUERY_KEY);
    assert_eq!(plugin.descriptor.host_api, HOST_API);
    assert_eq!(plugin.descriptor.scope, ScopeKind::Project);
    assert_eq!(plugin.descriptor.client_view, None);
    assert!(plugin.descriptor.requires.is_empty());
    assert_eq!(plugin.availability.state, AvailabilityState::Eligible);

    for selection in [None, Some(&[][..])] {
        let (core, dir) = open_with(selection, true);
        let pid = seed_all_states(&core, &dir);
        let actual = core.crew_maintenance_state(&pid).unwrap();
        assert_eq!(actual, core.crew_maintenance_state_original(&pid).unwrap());
        assert!(core.kernel.observations().is_empty());
        let expected = if selection.is_none() {
            AvailabilityState::Eligible
        } else {
            AvailabilityState::Unavailable
        };
        assert_eq!(state::<MaintenanceQuery>(&core), expected);
    }
}

#[test]
fn registered_read_matches_original_byte_for_byte_across_all_states() {
    let (core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let pid = seed_all_states(&core, &dir);
    assert_eq!(
        state::<MaintenanceQuery>(&core),
        AvailabilityState::Eligible
    );
    let original = core.crew_maintenance_state_original(&pid).unwrap();
    let actual = core.crew_maintenance_state(&pid).unwrap();
    assert_eq!(actual.features.len(), 5);
    assert_eq!(actual, original);
    assert_eq!(
        serde_json::to_vec(&actual).unwrap(),
        serde_json::to_vec(&original).unwrap()
    );
    let obs = core.kernel.observations();
    assert_eq!(obs.len(), 1);
    assert_eq!(obs[0].plugin_id, "orbyn.crew.maintenance");
    assert_eq!(obs[0].query_key, QUERY_KEY);
    assert_eq!(obs[0].outcome, Outcome::Ok);
    assert_eq!(state::<MaintenanceQuery>(&core), AvailabilityState::Ready);
}

#[test]
fn trust_preview_and_not_found_refuse_without_fallback() {
    let (off, dir) = open_with(Some(&[QUERY_KEY]), false);
    let proj = fixtures::project(&off, &dir.path().to_string_lossy(), "PrevOff", false);
    off.store.trust_project(&proj.id, "test").unwrap();
    assert!(matches!(
        off.crew_maintenance_state(&proj.id),
        Err(CoreError::NotFound(_))
    ));
    assert!(off.kernel.observations().is_empty());

    let (mut core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let untrusted = fixtures::project(&core, &dir.path().to_string_lossy(), "Untrusted", false);
    assert!(matches!(
        core.crew_maintenance_state(&untrusted.id),
        Err(CoreError::FolderUntrusted)
    ));
    assert!(matches!(
        core.crew_maintenance_state("missing"),
        Err(CoreError::NotFound(_))
    ));
    assert!(core.kernel.observations().is_empty());

    let pid = seed_all_states(&core, &dir);
    core.kernel =
        installed_registry(|b| register_kernel_with_loader(b, untrust_before_read).unwrap());
    assert!(matches!(
        core.crew_maintenance_state(&pid),
        Err(CoreError::FolderUntrusted)
    ));
    let obs = core.kernel.observations();
    assert_eq!(obs.len(), 1);
    assert_eq!(obs[0].outcome, Outcome::Refused);
    assert_eq!(obs[0].cause.as_deref(), Some("untrusted"));
    assert_eq!(state::<MaintenanceQuery>(&core), AvailabilityState::Ready);
}

#[tokio::test]
async fn injected_failure_cancellation_and_shutdown_fall_back_to_original() {
    let (mut core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let pid = seed_all_states(&core, &dir);
    let expected = core.crew_maintenance_state_original(&pid).unwrap();

    let reader = MaintenanceReader::for_project(&core.store, &pid).unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(matches!(
        load_features(&reader, CallCancel::from_token(&cancel)),
        Err(CoreError::Internal(_))
    ));

    core.kernel = installed_registry(|b| register_kernel_with_loader(b, failing_loader).unwrap());
    assert_eq!(core.crew_maintenance_state(&pid).unwrap(), expected);
    let obs = core.kernel.observations();
    assert_eq!(obs.len(), 1);
    assert_eq!(obs[0].outcome, Outcome::Failed);
    assert_eq!(obs[0].cause.as_deref(), Some("internal"));

    core.kernel = installed_registry(|b| register_kernel(b).unwrap());
    core.shutdown().await;
    assert_eq!(state::<MaintenanceQuery>(&core), AvailabilityState::Stopped);
    assert_eq!(core.crew_maintenance_state(&pid).unwrap(), expected);
}

#[test]
fn maintenance_selection_does_not_interfere_with_briefing_or_plan() {
    let (core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let pid = seed_all_states(&core, &dir);
    core.crew_maintenance_state(&pid).unwrap();
    core.crew_return_briefing(&pid).unwrap();
    assert_eq!(core.kernel.observations().len(), 1);
    assert_eq!(core.kernel.observations()[0].query_key, QUERY_KEY);
    assert_eq!(state::<BriefingQuery>(&core), AvailabilityState::Eligible);
    assert_eq!(state::<PlanQuery>(&core), AvailabilityState::Eligible);
}
