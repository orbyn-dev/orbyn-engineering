//! Registered Return Briefing through the Kernel: parity with the original, fallback on
//! internal/blocked/disabled failures, refusal never retried, and restart recovery.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use orbyn_contracts::{
    AlwaysOnObservationKind, CrewReturnBriefing, RecordDecisionRequest, RecordObservationRequest,
};

use super::super::kernel::{
    BRIEFING_PLUGIN, BriefingQuery, BriefingReader, load_snapshot, register_kernel,
    register_kernel_with_loader,
};
use super::super::read::BriefingSnapshot;
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    AvailabilityState, Call, CallCancel, CancelToken, HOST_API, Outcome, QueryHandler, Registry,
    RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};

pub(super) fn open_with(reads: &[&str]) -> (Core, crate::testing::TempDir) {
    open_with_preview(reads, true)
}

fn open_with_preview(reads: &[&str], crew_preview: bool) -> (Core, crate::testing::TempDir) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = crew_preview;
    cfg.crew_confine_workers = false;
    cfg.kernel_reads = reads.iter().map(|key| (*key).to_owned()).collect();
    (Core::open(cfg).unwrap(), dir)
}

pub(super) fn trusted_project_with_record(core: &Core, dir: &crate::testing::TempDir) -> String {
    let project = fixtures::project(core, &dir.path().to_string_lossy(), "BriefingKernel", false);
    core.store.trust_project(&project.id, "test").unwrap();
    core.record_always_on_observation(
        &project.id,
        RecordObservationRequest {
            kind: AlwaysOnObservationKind::CiFailure,
            source_key: "github:ci".into(),
            revision: "rev-2".into(),
            dedup_key: "ci:main:unit".into(),
            summary: "Unit suite failed on auth_refresh".into(),
            owned_paths: vec![],
            evidence_uri: None,
            status: None,
        },
        None,
    )
    .unwrap();
    project.id
}

pub(super) fn normalized(mut briefing: CrewReturnBriefing) -> CrewReturnBriefing {
    briefing.generated_at.clear();
    briefing
}

fn failing_snapshot(
    _reader: &BriefingReader<'_>,
    _generated_at: &str,
    _cancel: CallCancel<'_>,
) -> Result<BriefingSnapshot> {
    Err(CoreError::Internal(
        "injected snapshot loader failure".into(),
    ))
}

pub(super) fn fake_briefing(project_id: &str) -> CrewReturnBriefing {
    CrewReturnBriefing {
        project_id: project_id.to_owned(),
        verified_outcomes: vec![],
        unresolved_blockers: vec![],
        decisions_needing_attention: vec![],
        discovered_regressions: vec![],
        paused_checkpoints: vec![],
        recommended_next_actions: vec!["registered-value".into()],
        routines: vec![],
        paused_routine_receipts: Some(vec![]),
        generated_at: "2026-12-17T00:00:00Z".into(),
    }
}

pub(super) fn installed_registry(
    install: impl FnOnce(&mut RegistryBuilder),
) -> crate::plugins::kernel::Registry {
    let mut builder = RegistryBuilder::new();
    install(&mut builder);
    builder.build().unwrap()
}

#[test]
fn the_shipped_briefing_registrations_build_and_report_availability() {
    let mut builder = RegistryBuilder::new();
    register_kernel(&mut builder).unwrap();
    let registry = builder.build().unwrap();
    let plugins = registry.plugins();
    assert_eq!(plugins.len(), 1);
    let query = plugins
        .iter()
        .find(|report| report.descriptor.id == "orbyn.crew.return-briefing")
        .unwrap();
    assert_eq!(query.availability.state, AvailabilityState::Eligible);
    assert!(query.descriptor.requires.is_empty());
    assert_eq!(query.descriptor.scope, ScopeKind::Project);
    assert_eq!(query.descriptor.host_api, HOST_API);
}

#[test]
fn registered_selection_matches_the_original_and_is_observed() {
    let (core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    let original = core.crew_return_briefing_original(&project_id).unwrap();
    let actual = core.crew_return_briefing(&project_id).unwrap();
    assert_eq!(normalized(actual.clone()), normalized(original));
    assert!(actual.generated_at.ends_with('Z') && actual.generated_at.len() >= 20);

    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].plugin_id, "orbyn.crew.return-briefing");
    assert_eq!(observations[0].plugin_version, "1.0.0");
    assert_eq!(observations[0].query_key, "crew.briefing.read.v1");
    assert_eq!(observations[0].outcome, Outcome::Ok);
    assert_eq!(
        core.kernel.read_availability::<BriefingQuery>().state,
        AvailabilityState::Ready
    );
}

#[test]
fn legacy_selection_keeps_the_original_path() {
    for reads in [&[][..], &["crew.other.read.v1"][..]] {
        let (core, dir) = open_with(reads);
        let project_id = trusted_project_with_record(&core, &dir);
        let actual = core.crew_return_briefing(&project_id).unwrap();
        let original = core.crew_return_briefing_original(&project_id).unwrap();
        assert_eq!(normalized(actual), normalized(original));
        assert!(core.kernel.observations().is_empty());
    }
}

#[test]
fn selecting_only_the_thread_plan_keeps_briefing_on_the_original_path() {
    let (core, dir) = open_with(&["thread.plan.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    let expected = core.crew_return_briefing_original(&project_id).unwrap();
    let actual = core.crew_return_briefing(&project_id).unwrap();

    assert_eq!(normalized(actual), normalized(expected));
    assert!(core.kernel.observations().is_empty());
    // Partial rollback leaves the registry installed but the briefing plugin inactive.
    assert_eq!(
        core.kernel.read_availability::<BriefingQuery>().state,
        AvailabilityState::Eligible
    );
}

#[test]
fn wildcard_selection_routes_the_registered_read() {
    let (core, dir) = open_with(&["*"]);
    let project_id = trusted_project_with_record(&core, &dir);
    core.crew_return_briefing(&project_id).unwrap();
    assert_eq!(core.kernel.observations().len(), 1);
    assert_eq!(core.kernel.observations()[0].outcome, Outcome::Ok);
}

#[test]
fn a_failing_snapshot_loader_falls_back_to_the_original() {
    let (mut core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    core.kernel = installed_registry(|builder| {
        register_kernel_with_loader(builder, failing_snapshot).unwrap();
    });

    let expected = normalized(core.crew_return_briefing_original(&project_id).unwrap());
    let actual = core.crew_return_briefing(&project_id).unwrap();
    assert_eq!(normalized(actual), expected);
    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].outcome, Outcome::Failed);
    assert_eq!(observations[0].cause.as_deref(), Some("internal"));
    assert!(!format!("{observations:?}").contains("injected snapshot loader failure"));
}

#[test]
fn a_failing_briefing_factory_falls_back_to_the_original() {
    let (mut core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    core.kernel = installed_registry(|builder| {
        builder
            .register_query::<BriefingQuery>(BRIEFING_PLUGIN, |_| {
                Err("briefing factory unavailable".into())
            })
            .unwrap();
    });

    let expected = normalized(core.crew_return_briefing_original(&project_id).unwrap());
    let actual = core.crew_return_briefing(&project_id).unwrap();
    assert_eq!(normalized(actual), expected);
    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].outcome, Outcome::Failed);
    assert!(
        observations[0]
            .cause
            .as_deref()
            .is_some_and(|reason| reason.contains("briefing factory unavailable")),
        "{:?}",
        observations[0].cause
    );
    assert_eq!(
        core.kernel
            .plugin_availability("orbyn.crew.return-briefing")
            .unwrap()
            .state,
        AvailabilityState::Failed
    );
}

#[test]
fn load_snapshot_stops_when_cancelled() {
    let (core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    let reader = BriefingReader::for_project(&core.store, &project_id).unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(matches!(
        load_snapshot(
            &reader,
            "2026-12-17T00:00:00Z",
            CallCancel::from_token(&cancel)
        ),
        Err(CoreError::Internal(_))
    ));
}

struct ScriptedHandler {
    calls: Arc<AtomicUsize>,
}

impl QueryHandler<BriefingQuery> for ScriptedHandler {
    fn read(&self, call: Call<'_, BriefingQuery>) -> Result<CrewReturnBriefing> {
        match self.calls.fetch_add(1, Ordering::SeqCst) {
            0 => Err(CoreError::FolderUntrusted),
            1 => Err(CoreError::NotFound("project".into())),
            _ => Ok(fake_briefing(call.reader.project_id())),
        }
    }
}

#[test]
fn refusals_never_fall_back_but_a_registered_result_is_used() {
    let (mut core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    let calls = Arc::new(AtomicUsize::new(0));
    let scripted = Arc::clone(&calls);
    core.kernel = installed_registry(|builder| {
        builder
            .register_query::<BriefingQuery>(BRIEFING_PLUGIN, move |_deps| {
                Ok(Box::new(ScriptedHandler {
                    calls: Arc::clone(&scripted),
                }) as Box<dyn QueryHandler<BriefingQuery>>)
            })
            .unwrap();
    });

    // The trusted project would let the original succeed; a denial must surface unchanged.
    assert!(matches!(
        core.crew_return_briefing(&project_id),
        Err(CoreError::FolderUntrusted)
    ));
    assert!(matches!(
        core.crew_return_briefing(&project_id),
        Err(CoreError::NotFound(_))
    ));
    let actual = core.crew_return_briefing(&project_id).unwrap();
    assert_eq!(
        actual.recommended_next_actions,
        vec!["registered-value".to_owned()]
    );
    assert!(
        normalized(actual) != normalized(core.crew_return_briefing_original(&project_id).unwrap())
    );
    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 3);
    assert_eq!(observations[0].outcome, Outcome::Refused);
    assert_eq!(observations[0].cause.as_deref(), Some("untrusted"));
    assert_eq!(observations[1].outcome, Outcome::Refused);
    assert_eq!(observations[1].cause.as_deref(), Some("not_found"));
    assert_eq!(observations[2].outcome, Outcome::Ok);
}

#[test]
fn a_disabled_briefing_plugin_falls_back_to_the_original() {
    let (mut core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    core.kernel = installed_registry(|builder| {
        register_kernel(builder).unwrap();
        builder.disable("orbyn.crew.return-briefing");
    });
    let expected = normalized(core.crew_return_briefing_original(&project_id).unwrap());
    let actual = core.crew_return_briefing(&project_id).unwrap();
    assert_eq!(normalized(actual), expected);
    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].outcome, Outcome::Unavailable);
    assert_eq!(
        core.kernel.read_availability::<BriefingQuery>().state,
        AvailabilityState::Disabled
    );
}

#[test]
fn restart_recovers_a_fresh_registered_read() {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    cfg.kernel_reads = vec!["crew.briefing.read.v1".into()];
    let project_id = {
        let core = Core::open(cfg.clone()).unwrap();
        let project_id = trusted_project_with_record(&core, &dir);
        let actual = core.crew_return_briefing(&project_id).unwrap();
        let original = core.crew_return_briefing_original(&project_id).unwrap();
        assert_eq!(normalized(actual), normalized(original));
        assert_eq!(core.kernel.observations().len(), 1);
        project_id
    };
    let reopened = Core::open(cfg).unwrap();
    let actual = reopened.crew_return_briefing(&project_id).unwrap();
    let original = reopened.crew_return_briefing_original(&project_id).unwrap();
    assert_eq!(normalized(actual), normalized(original));
    let observations = reopened.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].outcome, Outcome::Ok);
    assert_eq!(
        reopened.kernel.read_availability::<BriefingQuery>().state,
        AvailabilityState::Ready
    );
}

#[test]
fn an_empty_registry_falls_back_to_the_original() {
    let (mut core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    core.kernel = Registry::empty();
    let expected = normalized(core.crew_return_briefing_original(&project_id).unwrap());
    let actual = core.crew_return_briefing(&project_id).unwrap();
    assert_eq!(normalized(actual), expected);
    assert!(core.kernel.observations().is_empty());
    assert_eq!(
        core.kernel.read_availability::<BriefingQuery>().state,
        AvailabilityState::Unavailable
    );
}

#[test]
fn registered_selection_keeps_preview_and_trust_gates_before_the_kernel() {
    // Crew Preview off: the gate answers NotFound before any scope or reader exists.
    let (preview_off, dir) = open_with_preview(&["crew.briefing.read.v1"], false);
    let project = fixtures::project(
        &preview_off,
        &dir.path().to_string_lossy(),
        "BriefingKernelPreviewOff",
        false,
    );
    preview_off
        .store
        .trust_project(&project.id, "test")
        .unwrap();
    assert!(matches!(
        preview_off.crew_return_briefing(&project.id),
        Err(CoreError::NotFound(_))
    ));
    assert!(preview_off.kernel.observations().is_empty());

    // Trust revoked after a successful registered read: the gate answers FolderUntrusted and the
    // kernel is never asked again, so a denial cannot be retried through another path.
    let (core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    let expected = normalized(core.crew_return_briefing_original(&project_id).unwrap());
    assert_eq!(
        normalized(core.crew_return_briefing(&project_id).unwrap()),
        expected
    );
    assert_eq!(core.kernel.observations().len(), 1);
    core.store.untrust_project_for_test(&project_id);
    assert!(matches!(
        core.crew_return_briefing(&project_id),
        Err(CoreError::FolderUntrusted)
    ));
    assert_eq!(
        core.kernel.observations().len(),
        1,
        "the gate must reject before the kernel is invoked"
    );
}

#[test]
fn briefing_reader_carries_validated_project_scope_and_rejects_invalid_ids() {
    let (core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    assert!(BriefingReader::for_project(&core.store, "").is_err());
    assert!(BriefingReader::for_project(&core.store, "bad\nid").is_err());
    let reader = BriefingReader::for_project(&core.store, &project_id).unwrap();
    assert_eq!(reader.scope(), RequestScope::project(&project_id).unwrap());
    core.crew_return_briefing(&project_id).unwrap();
}

#[test]
fn two_trusted_projects_read_their_own_registered_briefing() {
    let (core, dir) = open_with(&["crew.briefing.read.v1"]);
    let first = trusted_project_with_record(&core, &dir);
    let second_path = dir.path().join("second-project");
    let second = fixtures::project(
        &core,
        &second_path.to_string_lossy(),
        "BriefingKernelSecond",
        false,
    );
    core.store.trust_project(&second.id, "test").unwrap();

    let one = core.crew_return_briefing(&first).unwrap();
    assert_eq!(one.project_id, first);
    assert_eq!(one.discovered_regressions.len(), 1);
    let two = core.crew_return_briefing(&second.id).unwrap();
    assert_eq!(two.project_id, second.id);
    assert!(two.discovered_regressions.is_empty());
    assert_eq!(core.kernel.observations().len(), 2);
}

#[test]
fn legacy_selection_keeps_the_original_preview_missing_and_untrusted_gates() {
    // Preview off on the explicit legacy path: the original gate answers NotFound.
    let (core, dir) = open_with_preview(&[], false);
    let project = fixtures::project(
        &core,
        &dir.path().to_string_lossy(),
        "BriefingLegacyPreviewOff",
        false,
    );
    core.store.trust_project(&project.id, "test").unwrap();
    assert!(matches!(
        core.crew_return_briefing(&project.id),
        Err(CoreError::NotFound(_))
    ));

    // Untrusted and missing projects keep their original refusals on the legacy path.
    let (core, dir) = open_with(&[]);
    let project = fixtures::project(
        &core,
        &dir.path().to_string_lossy(),
        "BriefingLegacyUntrusted",
        false,
    );
    assert!(matches!(
        core.crew_return_briefing(&project.id),
        Err(CoreError::FolderUntrusted)
    ));
    assert!(matches!(
        core.crew_return_briefing("missing-project"),
        Err(CoreError::NotFound(_))
    ));
    assert!(core.kernel.observations().is_empty());
}

pub(super) fn seed_decision(core: &Core, project_id: &str) {
    core.crew_record_decision(
        project_id,
        RecordDecisionRequest {
            domain: "auth".into(),
            setting_key: Some("session_ttl".into()),
            title: "Keep JWT TTL at 15m".into(),
            rule_summary: "Access tokens must expire within 15 minutes.".into(),
            choice_kind: "policy".into(),
            rationale: None,
            assumptions: None,
            invalidation_conditions: None,
            source_kind: None,
            source_ref_id: None,
            origin_revision: Some("rev-2".into()),
            scopes: None,
        },
    )
    .unwrap();
}

fn untrust_before_decisions_read(
    reader: &BriefingReader<'_>,
    _generated_at: &str,
    _cancel: CallCancel<'_>,
) -> Result<BriefingSnapshot> {
    reader.untrust_for_test();
    let _decisions = reader.decisions_for_test()?;
    unreachable!("read 1 (decisions) must refuse an untrusted project before reaching read 2")
}

fn untrust_before_checkpoints_read(
    reader: &BriefingReader<'_>,
    _generated_at: &str,
    _cancel: CallCancel<'_>,
) -> Result<BriefingSnapshot> {
    let decisions = reader.decisions_for_test()?;
    assert!(
        !decisions.is_empty(),
        "read 1 (decisions) must succeed while the project is still trusted"
    );
    reader.untrust_for_test();
    let _checkpoints = reader.checkpoints_for_test()?;
    unreachable!("read 2 (checkpoints) must refuse after mid-snapshot trust revocation")
}

#[test]
fn trust_revoked_after_host_gate_before_first_read_refuses_without_fallback() {
    let (mut core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    seed_decision(&core, &project_id);
    core.kernel = installed_registry(|builder| {
        register_kernel_with_loader(builder, untrust_before_decisions_read).unwrap();
    });

    assert!(matches!(
        core.crew_return_briefing(&project_id),
        Err(CoreError::FolderUntrusted)
    ));
    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].plugin_id, "orbyn.crew.return-briefing");
    assert_eq!(observations[0].query_key, "crew.briefing.read.v1");
    assert_eq!(observations[0].outcome, Outcome::Refused);
    assert_eq!(observations[0].cause.as_deref(), Some("untrusted"));
    assert_eq!(
        core.kernel.read_availability::<BriefingQuery>().state,
        AvailabilityState::Ready
    );
}

#[test]
fn trust_revoked_mid_snapshot_before_checkpoints_refuses_without_fallback() {
    let (mut core, dir) = open_with(&["crew.briefing.read.v1"]);
    let project_id = trusted_project_with_record(&core, &dir);
    seed_decision(&core, &project_id);
    core.kernel = installed_registry(|builder| {
        register_kernel_with_loader(builder, untrust_before_checkpoints_read).unwrap();
    });

    assert!(matches!(
        core.crew_return_briefing(&project_id),
        Err(CoreError::FolderUntrusted)
    ));
    let observations = core.kernel.observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].plugin_id, "orbyn.crew.return-briefing");
    assert_eq!(observations[0].query_key, "crew.briefing.read.v1");
    assert_eq!(observations[0].outcome, Outcome::Refused);
    assert_eq!(observations[0].cause.as_deref(), Some("untrusted"));
    assert_eq!(
        core.kernel.read_availability::<BriefingQuery>().state,
        AvailabilityState::Ready
    );
}
