//! Kernel query tests for `crew.always_on.read.v1`: lazy registration, opt-in default,
//! rollback, byte-identical parity, trust/preview/not-found refusals, cancellation,
//! injected failure fallback, and `Core::shutdown()` drain.

use orbyn_contracts::{
    AcquireRunnerLeaseRequest, AlwaysOnObservationKind, AlwaysOnState, RecordObservationRequest,
};

use super::kernel::{
    ALWAYS_ON_PLUGIN, AlwaysOnReadQuery, AlwaysOnReader, QUERY_KEY, load_always_on_state,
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

fn obs_req(dedup_key: &str, summary: &str) -> RecordObservationRequest {
    RecordObservationRequest {
        kind: AlwaysOnObservationKind::CiFailure,
        source_key: "github:ci".into(),
        revision: "rev-1".into(),
        dedup_key: dedup_key.into(),
        summary: summary.into(),
        owned_paths: vec![],
        evidence_uri: Some("artifact://ci".into()),
        status: None,
    }
}

fn seed_all_states(core: &Core, dir: &crate::testing::TempDir) -> String {
    let project = fixtures::project(core, &dir.path().to_string_lossy(), "AlwaysOnKernel", false);
    core.store.trust_project(&project.id, "test").unwrap();
    let rec = |key: &str, summary: &str, ts: &str| {
        core.record_always_on_observation(&project.id, obs_req(key, summary), Some(ts))
            .unwrap()
    };
    rec("ci:open", "Open failure", "2026-12-18T01:00:00Z");
    rec("ci:resolved", "Resolved failure", "2026-12-18T01:05:00Z");
    core.resolve_always_on_observation(&project.id, "ci:resolved", Some("2026-12-18T01:10:00Z"))
        .unwrap();
    core.record_always_on_offline_error(
        &project.id,
        obs_req("ci:offline", "Offline reader error"),
        Some("2026-12-18T01:15:00Z"),
    )
    .unwrap();
    let dismissed = rec("ci:dismissed", "Dismissed failure", "2026-12-18T01:20:00Z");
    core.crew_dismiss_always_on_observation(&project.id, &dismissed.id)
        .unwrap();
    let lease = AcquireRunnerLeaseRequest {
        job_key: "watch:ci".into(),
        owner_host: "runner-a".into(),
        ttl_secs: 120,
        stuck_timeout_secs: 600,
    };
    core.acquire_runner_lease(&project.id, lease, Some("2026-12-18T01:25:00Z"))
        .unwrap();
    project.id
}

fn installed_registry(install: impl FnOnce(&mut RegistryBuilder)) -> Registry {
    let mut builder = RegistryBuilder::new();
    install(&mut builder);
    builder.build().unwrap()
}

fn failing_loader(_: &AlwaysOnReader<'_>, _: CallCancel<'_>) -> Result<AlwaysOnState> {
    Err(CoreError::Internal("injected always-on failure".into()))
}

fn untrust_before_observations(
    reader: &AlwaysOnReader<'_>,
    _: CallCancel<'_>,
) -> Result<AlwaysOnState> {
    reader.untrust_for_test();
    let _ = reader.observations()?;
    unreachable!("observations read must refuse after mid-query trust revocation")
}

fn untrust_before_leases(reader: &AlwaysOnReader<'_>, _: CallCancel<'_>) -> Result<AlwaysOnState> {
    let _ = reader.observations()?;
    reader.untrust_for_test();
    let _ = reader.runner_leases()?;
    unreachable!("leases read must refuse after mid-query trust revocation")
}

#[test]
fn lazy_registration_opt_in_default_and_rollback_stay_on_original() {
    let reg = installed_registry(|b| register_kernel(b).unwrap());
    let plugin = &reg.plugins()[0];
    assert_eq!(plugin.descriptor.id, ALWAYS_ON_PLUGIN.id);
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
        let actual = core.crew_always_on_state(&pid).unwrap();
        assert_eq!(actual, core.crew_always_on_state_original(&pid).unwrap());
        assert!(core.kernel.observations().is_empty());
        let expected = if selection.is_none() {
            AvailabilityState::Eligible
        } else {
            AvailabilityState::Unavailable
        };
        assert_eq!(state::<AlwaysOnReadQuery>(&core), expected);
    }

    let (mut core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let pid = seed_all_states(&core, &dir);
    let registered = core.crew_always_on_state(&pid).unwrap();
    assert_eq!(core.kernel.observations().len(), 1);
    core.config.kernel_reads.retain(|k| k != QUERY_KEY);
    let rolled_back = core.crew_always_on_state(&pid).unwrap();
    assert_eq!(rolled_back, registered);
    assert_eq!(core.kernel.observations().len(), 1);
}

#[test]
fn registered_read_matches_original_byte_for_byte_across_all_states() {
    let (core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let pid = seed_all_states(&core, &dir);
    assert_eq!(
        state::<AlwaysOnReadQuery>(&core),
        AvailabilityState::Eligible
    );
    let original = core.crew_always_on_state_original(&pid).unwrap();
    let actual = core.crew_always_on_state(&pid).unwrap();
    assert_eq!(actual.observations.len(), 4);
    assert_eq!(actual.runner_leases.len(), 1);
    assert_eq!(actual, original);
    assert_eq!(
        serde_json::to_vec(&actual).unwrap(),
        serde_json::to_vec(&original).unwrap()
    );
    let obs = core.kernel.observations();
    assert_eq!(obs.len(), 1);
    assert_eq!(obs[0].plugin_id, "orbyn.crew.always_on");
    assert_eq!(obs[0].query_key, QUERY_KEY);
    assert_eq!(obs[0].outcome, Outcome::Ok);
    assert_eq!(state::<AlwaysOnReadQuery>(&core), AvailabilityState::Ready);
}

#[test]
fn trust_preview_and_not_found_refuse_without_fallback() {
    let (off, dir) = open_with(Some(&[QUERY_KEY]), false);
    let proj = fixtures::project(&off, &dir.path().to_string_lossy(), "PrevOff", false);
    off.store.trust_project(&proj.id, "test").unwrap();
    assert!(matches!(
        off.crew_always_on_state(&proj.id),
        Err(CoreError::NotFound(_))
    ));
    assert!(off.kernel.observations().is_empty());

    let (mut core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let untrusted = fixtures::project(&core, &dir.path().to_string_lossy(), "Untrusted", false);
    assert!(matches!(
        core.crew_always_on_state(&untrusted.id),
        Err(CoreError::FolderUntrusted)
    ));
    assert!(matches!(
        core.crew_always_on_state("missing"),
        Err(CoreError::NotFound(_))
    ));
    assert!(core.kernel.observations().is_empty());

    for loader in [untrust_before_observations, untrust_before_leases] {
        let pid = seed_all_states(&core, &dir);
        core.kernel = installed_registry(|b| register_kernel_with_loader(b, loader).unwrap());
        assert!(matches!(
            core.crew_always_on_state(&pid),
            Err(CoreError::FolderUntrusted)
        ));
        let obs = core.kernel.observations();
        assert_eq!(obs.len(), 1);
        assert_eq!(obs[0].outcome, Outcome::Refused);
        assert_eq!(obs[0].cause.as_deref(), Some("untrusted"));
        assert_eq!(state::<AlwaysOnReadQuery>(&core), AvailabilityState::Ready);
    }
}

#[tokio::test]
async fn cancellation_injected_failure_and_shutdown_fall_back_to_original() {
    let (mut core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let pid = seed_all_states(&core, &dir);
    let expected = core.crew_always_on_state_original(&pid).unwrap();

    let reader = AlwaysOnReader::for_project(&core.store, &pid).unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(matches!(
        load_always_on_state(&reader, CallCancel::from_token(&cancel)),
        Err(CoreError::Internal(_))
    ));

    core.kernel = installed_registry(|b| register_kernel_with_loader(b, failing_loader).unwrap());
    assert_eq!(core.crew_always_on_state(&pid).unwrap(), expected);
    let obs = core.kernel.observations();
    assert_eq!(obs.len(), 1);
    assert_eq!(obs[0].outcome, Outcome::Failed);
    assert_eq!(obs[0].cause.as_deref(), Some("internal"));

    core.kernel = installed_registry(|b| register_kernel(b).unwrap());
    core.shutdown().await;
    assert_eq!(
        state::<AlwaysOnReadQuery>(&core),
        AvailabilityState::Stopped
    );
    assert_eq!(core.crew_always_on_state(&pid).unwrap(), expected);
}

#[test]
fn always_on_selection_does_not_interfere_with_briefing_or_plan() {
    let (core, dir) = open_with(Some(&[QUERY_KEY]), true);
    let pid = seed_all_states(&core, &dir);
    core.crew_always_on_state(&pid).unwrap();
    core.crew_return_briefing(&pid).unwrap();
    assert_eq!(core.kernel.observations().len(), 1);
    assert_eq!(core.kernel.observations()[0].query_key, QUERY_KEY);
    assert_eq!(state::<BriefingQuery>(&core), AvailabilityState::Eligible);
    assert_eq!(state::<PlanQuery>(&core), AvailabilityState::Eligible);
}
