//! Build-time validation: identities, contract versions, duplicate ownership, dependencies,
//! cycles and scope boundaries. This file lives at `tests/build.rs`; `mod build` names it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

#[test]
fn registration_refuses_invalid_identities_and_contract_versions() {
    let api = KernelPluginDescriptor {
        host_api: 2,
        ..desc("test.api", "test.probe.v1", &[])
    };
    let error = RegistryBuilder::new()
        .register_query::<ProbeQuery>(api, factory::<ProbeQuery, _>(ok_probe()))
        .unwrap_err();
    assert!(error.contains("host API 2"), "{error}");

    let version = KernelPluginDescriptor {
        version: "1.0",
        ..desc("test.version", "test.probe.v1", &[])
    };
    let error = RegistryBuilder::new()
        .register_query::<ProbeQuery>(version, factory::<ProbeQuery, _>(ok_probe()))
        .unwrap_err();
    assert!(error.contains("major.minor.patch"), "{error}");

    let id = KernelPluginDescriptor {
        id: "Bad Id",
        ..desc("test.id", "test.probe.v1", &[])
    };
    let error = RegistryBuilder::new()
        .register_query::<ProbeQuery>(id, factory::<ProbeQuery, _>(ok_probe()))
        .unwrap_err();
    assert!(error.contains("plugin id"), "{error}");

    let wrong_key = desc("test.key", "test.other.v1", &[]);
    let error = RegistryBuilder::new()
        .register_query::<ProbeQuery>(wrong_key, factory::<ProbeQuery, _>(ok_probe()))
        .unwrap_err();
    assert!(
        error.contains("descriptor provides `test.other.v1`"),
        "{error}"
    );

    let wrong_scope = KernelPluginDescriptor {
        scope: ScopeKind::Thread,
        ..desc("test.scope", "test.probe.v1", &[])
    };
    let error = RegistryBuilder::new()
        .register_query::<ProbeQuery>(wrong_scope, factory::<ProbeQuery, _>(ok_probe()))
        .unwrap_err();
    assert!(error.contains("thread scope"), "{error}");

    let self_required = desc("test.self", "test.probe.v1", &["test.probe.v1"]);
    let error = RegistryBuilder::new()
        .register_query::<ProbeQuery>(self_required, factory::<ProbeQuery, _>(ok_probe()))
        .unwrap_err();
    assert!(error.contains("requires its own capability"), "{error}");

    let bad_requirement = desc("test.req", "test.probe.v1", &["Not A Key"]);
    let error = RegistryBuilder::new()
        .register_query::<ProbeQuery>(bad_requirement, factory::<ProbeQuery, _>(ok_probe()))
        .unwrap_err();
    assert!(error.contains("required capability"), "{error}");

    // A service factory can only be registered under the key it provides.
    let error = RegistryBuilder::new()
        .register_service::<TestService>(
            desc("test.aux", "test.service.v1", &[]),
            &AUX_SERVICE,
            |_| Ok(TestService::new("aux")),
        )
        .unwrap_err();
    assert!(error.contains("descriptor provides"), "{error}");
}

#[test]
fn registration_refuses_duplicate_ids_and_capabilities() {
    let mut builder = RegistryBuilder::new();
    register_service(&mut builder, "test.one", "test.service.v1", "one").unwrap();
    let duplicate_id = builder
        .register_service::<TestService>(desc("test.one", "test.aux.v1", &[]), &AUX_SERVICE, |_| {
            Ok(TestService::new("two"))
        })
        .unwrap_err();
    assert!(
        duplicate_id.contains("duplicate plugin id `test.one`"),
        "{duplicate_id}"
    );

    let mut builder = RegistryBuilder::new();
    register_service(&mut builder, "test.one", "test.service.v1", "one").unwrap();
    let duplicate_capability = builder
        .register_service::<TestService>(
            desc("test.two", "test.service.v1", &[]),
            &TEST_SERVICE,
            |_| Ok(TestService::new("two")),
        )
        .unwrap_err();
    assert!(
        duplicate_capability.contains("already has a provider"),
        "{duplicate_capability}"
    );
    assert!(
        duplicate_capability.contains("test.one"),
        "{duplicate_capability}"
    );
}

#[test]
fn registration_resolves_dependencies_and_refuses_missing_cross_scope_or_cyclic_ones() {
    // Missing required capability.
    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &["test.missing.v1"], ok_probe()).unwrap();
    let error = builder.build().unwrap_err();
    assert!(error.contains("requires `test.missing.v1`"), "{error}");
    assert!(error.contains("no registered plugin provides"), "{error}");

    // Cross-scope dependency: a thread query requiring a project service.
    let mut builder = RegistryBuilder::new();
    register_service(&mut builder, "test.svc", "test.service.v1", "svc").unwrap();
    let thread_descriptor = KernelPluginDescriptor {
        id: "test.thread",
        version: "1.0.0",
        host_api: HOST_API,
        scope: ScopeKind::Thread,
        provides: "test.thread.v1",
        requires: &["test.service.v1"],
    };
    builder
        .register_query::<ThreadQuery>(
            thread_descriptor,
            factory::<ThreadQuery, _>(|_call| Ok("thread".to_owned())),
        )
        .unwrap();
    let error = builder.build().unwrap_err();
    assert!(error.contains("must share a scope"), "{error}");

    // Cycle: A requires B and B requires A; the error names the path.
    const KEY_A: ServiceKey<TestService> = ServiceKey::new("test.a.v1");
    const KEY_B: ServiceKey<TestService> = ServiceKey::new("test.b.v1");
    let mut builder = RegistryBuilder::new();
    builder
        .register_service::<TestService>(
            desc("test.a", "test.a.v1", &["test.b.v1"]),
            &KEY_A,
            |_| Ok(TestService::new("a")),
        )
        .unwrap();
    builder
        .register_service::<TestService>(
            desc("test.b", "test.b.v1", &["test.a.v1"]),
            &KEY_B,
            |_| Ok(TestService::new("b")),
        )
        .unwrap();
    let error = builder.build().unwrap_err();
    assert!(error.contains("dependency cycle"), "{error}");
    assert!(error.contains("test.a -> test.b -> test.a"), "{error}");

    // Disabling an unknown plugin is refused at build.
    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &[], ok_probe()).unwrap();
    builder.disable("test.none");
    let error = builder.build().unwrap_err();
    assert!(
        error.contains("cannot disable unknown plugin `test.none`"),
        "{error}"
    );

    // A resolved dependency graph builds without activating anything.
    let built = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&built);
    let mut builder = RegistryBuilder::new();
    builder
        .register_service::<TestService>(
            desc("test.svc", "test.service.v1", &[]),
            &TEST_SERVICE,
            move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(TestService::new("svc"))
            },
        )
        .unwrap();
    register_probe(&mut builder, &["test.service.v1"], ok_probe()).unwrap();
    let registry = builder.build().unwrap();
    assert_eq!(built.load(Ordering::SeqCst), 0);
    assert_eq!(registry.plugins().len(), 2);
    assert_eq!(
        registry.read_availability::<ProbeQuery>().state,
        AvailabilityState::Eligible
    );
    assert_eq!(
        registry.plugin_availability("test.svc").unwrap().state,
        AvailabilityState::Eligible
    );
    assert!(registry.plugin_availability("unknown").is_none());
}

#[test]
fn registration_refuses_kind_mismatches_and_bad_shapes() {
    // A query capability is not a service dependency, for a query or a service plugin.
    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &[], ok_probe()).unwrap();
    builder
        .register_service::<TestService>(
            desc("test.svc", "test.service.v1", &["test.probe.v1"]),
            &TEST_SERVICE,
            |_| Ok(TestService::new("svc")),
        )
        .unwrap();
    let error = builder.build().unwrap_err();
    assert!(error.contains("provides as a query"), "{error}");

    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &[], ok_probe()).unwrap();
    builder
        .register_query::<SecondQuery>(
            desc("test.second", "test.second.v1", &["test.probe.v1"]),
            factory::<SecondQuery, _>(|_call| Ok("second".to_owned())),
        )
        .unwrap();
    let error = builder.build().unwrap_err();
    assert!(error.contains("provides as a query"), "{error}");

    // Shapes the builder owns even before dependency resolution.
    let duplicate = desc(
        "test.dup",
        "test.probe.v1",
        &["test.service.v1", "test.service.v1"],
    );
    let error = RegistryBuilder::new()
        .register_query::<ProbeQuery>(duplicate, factory::<ProbeQuery, _>(ok_probe()))
        .unwrap_err();
    assert!(error.contains("twice"), "{error}");

    const MANY: &[&str] = &["test.service.v1"; 17];
    let error = RegistryBuilder::new()
        .register_query::<ProbeQuery>(
            desc("test.many", "test.probe.v1", MANY),
            factory::<ProbeQuery, _>(ok_probe()),
        )
        .unwrap_err();
    assert!(
        error.contains("more than 16 required capabilities"),
        "{error}"
    );

    for (version, expected) in [
        ("01.0.0", "major.minor.patch"),
        ("1.0.0.0", "major.minor.patch"),
    ] {
        let descriptor = KernelPluginDescriptor {
            version,
            ..desc("test.version", "test.probe.v1", &[])
        };
        let error = RegistryBuilder::new()
            .register_query::<ProbeQuery>(descriptor, factory::<ProbeQuery, _>(ok_probe()))
            .unwrap_err();
        assert!(error.contains(expected), "{version}: {error}");
    }

    let duplicate_id = desc("test.probe", "test.probe.v1", &[]);
    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &[], ok_probe()).unwrap();
    let error = builder
        .register_query::<ProbeQuery>(duplicate_id, factory::<ProbeQuery, _>(ok_probe()))
        .unwrap_err();
    assert!(error.contains("duplicate plugin id"), "{error}");
}

#[test]
fn dependency_chain_depth_is_capped_at_build() {
    let max = crate::plugins::kernel::builder::MAX_DEPENDENCY_DEPTH;
    let build_chain = |depth: usize| {
        let mut builder = RegistryBuilder::new();
        let caps: Vec<&'static str> = (0..depth)
            .map(|i| Box::leak(format!("test.chain.{i}.v1").into_boxed_str()) as &'static str)
            .collect();
        for i in 0..depth {
            let id = Box::leak(format!("test.chain.{i}").into_boxed_str());
            let provides = caps[i];
            let requires: &'static [&'static str] = if i + 1 < depth {
                Box::leak(vec![caps[i + 1]].into_boxed_slice())
            } else {
                &[]
            };
            let key = ServiceKey::<TestService>::new(provides);
            builder
                .register_service::<TestService>(desc(id, provides, requires), &key, |_| {
                    Ok(TestService::new("chain"))
                })
                .unwrap();
        }
        builder.build()
    };
    let registry = build_chain(max).unwrap();
    assert_eq!(registry.plugins().len(), max);
    let error = build_chain(max + 1).unwrap_err();
    assert!(error.contains("dependency chain depth"), "{error}");
    assert!(error.contains(&format!("maximum is {max}")), "{error}");
}
