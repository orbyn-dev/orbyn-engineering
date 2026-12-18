//! Effective availability from validated registrations: disabled queries, blocked dependents,
//! kind confusion and the separate unregistered state. No plugin starts in this slice.

use super::*;

#[test]
fn availability_reports_disabled_query_unregistered_read_and_eligible_reads() {
    let empty = RegistryBuilder::new().build().unwrap();
    assert!(empty.plugins().is_empty());
    let missing = empty.read_availability::<ProbeQuery>();
    assert_eq!(missing.state, AvailabilityState::Unavailable);
    assert!(!missing.may_serve());

    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &[], ok_probe()).unwrap();
    builder.disable("test.probe");
    let registry = builder.build().unwrap();
    let disabled = registry.read_availability::<ProbeQuery>();
    assert_eq!(disabled.state, AvailabilityState::Disabled);
    assert!(!disabled.may_serve());
    assert_eq!(
        registry.plugin_availability("test.probe").unwrap().state,
        AvailabilityState::Disabled
    );
    assert!(registry.plugin_availability("test.missing").is_none());
}

#[test]
fn a_dependency_disabled_at_build_blocks_only_its_dependent() {
    let mut builder = RegistryBuilder::new();
    register_service(&mut builder, "test.svc", "test.service.v1", "svc").unwrap();
    register_probe(&mut builder, &["test.service.v1"], ok_probe()).unwrap();
    register_second(&mut builder, |_call| Ok("independent".to_owned())).unwrap();
    builder.disable("test.svc");
    let registry = builder.build().unwrap();

    let blocked = registry.read_availability::<ProbeQuery>();
    assert_eq!(blocked.state, AvailabilityState::Blocked);
    assert!(!blocked.may_serve());
    assert!(
        blocked
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("required plugin `test.svc`")
                && reason.contains("disabled")),
        "{:?}",
        blocked.reason
    );
    let second = registry.read_availability::<SecondQuery>();
    assert_eq!(second.state, AvailabilityState::Eligible);
    assert!(second.may_serve());

    let reports = registry.plugins();
    assert_eq!(reports.len(), 3);
    assert!(
        reports
            .iter()
            .any(|report| report.descriptor.id == "test.svc"
                && report.availability.state == AvailabilityState::Disabled)
    );
    assert!(
        reports
            .iter()
            .any(|report| report.descriptor.id == "test.probe"
                && report.availability.state == AvailabilityState::Blocked)
    );
    assert!(
        reports
            .iter()
            .any(|report| report.descriptor.id == "test.second"
                && report.availability.state == AvailabilityState::Eligible)
    );
}

#[test]
fn a_service_providing_a_query_key_never_makes_that_read_available() {
    // Same capability namespace, different kinds: a service plugin cannot satisfy a read query.
    let key = ServiceKey::<TestService>::new("test.probe.v1");
    let mut builder = RegistryBuilder::new();
    builder
        .register_service::<TestService>(
            desc("test.not-a-query", "test.probe.v1", &[]),
            &key,
            |_| Ok(TestService::new("service")),
        )
        .unwrap();
    let registry = builder.build().unwrap();
    let availability = registry.read_availability::<ProbeQuery>();
    assert_eq!(availability.state, AvailabilityState::Unavailable);
    assert!(!availability.may_serve());
    assert_eq!(
        registry
            .plugin_availability("test.not-a-query")
            .unwrap()
            .state,
        AvailabilityState::Eligible
    );
}
