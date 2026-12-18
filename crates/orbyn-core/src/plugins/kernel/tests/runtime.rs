//! Activation, invocation, failure isolation, availability and observations.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Barrier, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::*;
use crate::error::CoreError;

fn di_probe(
    project: impl Fn(&TestService) -> String + Send + Sync + 'static,
) -> impl Fn(&ServiceAccess<'_>) -> BuildResult<Box<dyn QueryHandler<ProbeQuery>>> {
    let project = Arc::new(project);
    move |deps| {
        let service = deps.required(&TEST_SERVICE)?;
        let value = project(&service);
        Ok(Box::new(handler::<ProbeQuery, _>(
            move |_call: &Call<'_, ProbeQuery>| Ok(value.clone()),
        )) as Box<dyn QueryHandler<ProbeQuery>>)
    }
}

#[test]
fn lazy_activation_is_shared_and_cached() {
    let built = Arc::new(AtomicUsize::new(0));
    let probe_built = Arc::new(AtomicUsize::new(0));
    let service_built = Arc::clone(&built);
    let probe_counter = Arc::clone(&probe_built);
    let mut builder = RegistryBuilder::new();
    builder
        .register_service::<TestService>(
            desc("test.svc", "test.service.v1", &[]),
            &TEST_SERVICE,
            move |_| {
                service_built.fetch_add(1, Ordering::SeqCst);
                Ok(TestService::new("svc"))
            },
        )
        .unwrap();
    builder
        .register_query::<ProbeQuery>(
            desc("test.probe", "test.probe.v1", &["test.service.v1"]),
            move |deps| {
                probe_counter.fetch_add(1, Ordering::SeqCst);
                let service = deps.required(&TEST_SERVICE)?;
                let value = service.value;
                Ok(Box::new(handler::<ProbeQuery, _>(
                    move |_call: &Call<'_, ProbeQuery>| Ok(value.to_owned()),
                )) as Box<dyn QueryHandler<ProbeQuery>>)
            },
        )
        .unwrap();
    let registry = builder.build().unwrap();
    assert_eq!(built.load(Ordering::SeqCst), 0);
    assert_eq!(probe_built.load(Ordering::SeqCst), 0);
    let scope = RequestScope::project("p1").unwrap();
    assert_eq!(registry.invoke::<ProbeQuery>(scope, ()).unwrap(), "svc");
    assert_eq!(registry.invoke::<ProbeQuery>(scope, ()).unwrap(), "svc");
    assert_eq!(built.load(Ordering::SeqCst), 1);
    assert_eq!(probe_built.load(Ordering::SeqCst), 1);
    assert_eq!(
        registry.read_availability::<ProbeQuery>().state,
        AvailabilityState::Ready
    );
    assert_eq!(
        registry.plugin_availability("test.svc").unwrap().state,
        AvailabilityState::Ready
    );
}

#[test]
fn concurrent_first_requests_share_one_activation() {
    let factory_calls = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&factory_calls);
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let entered = Arc::new(Mutex::new(entered_tx));
    let entered_factory = Arc::clone(&entered);
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let release_factory = Arc::clone(&release);
    let mut builder = RegistryBuilder::new();
    builder
        .register_query::<ProbeQuery>(desc("test.probe", "test.probe.v1", &[]), move |_deps| {
            calls.fetch_add(1, Ordering::SeqCst);
            let _ = entered_factory
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .send(());
            let (lock, condvar) = &*release_factory;
            let mut open = lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            while !*open {
                open = condvar
                    .wait(open)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            drop(open);
            Ok(
                Box::new(handler::<ProbeQuery, _>(|_call: &Call<'_, ProbeQuery>| {
                    Ok("ready".to_owned())
                })) as Box<dyn QueryHandler<ProbeQuery>>,
            )
        })
        .unwrap();
    let registry = Arc::new(builder.build().unwrap());
    let barrier = Arc::new(Barrier::new(6));
    let mut workers = Vec::new();
    for _ in 0..6 {
        let registry = Arc::clone(&registry);
        let barrier = Arc::clone(&barrier);
        workers.push(thread::spawn(move || {
            let scope = RequestScope::project("p-concurrent").unwrap();
            barrier.wait();
            registry.invoke::<ProbeQuery>(scope, ())
        }));
    }
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the shared activation started");
    // The first caller is inside the factory; wait until the other five are really parked on the
    // same activation, then confirm only one factory call exists.
    let deadline = Instant::now() + Duration::from_secs(10);
    while registry.waiters_for_test("test.probe") < 5 {
        assert!(
            Instant::now() < deadline,
            "five callers should queue on the shared activation"
        );
        thread::yield_now();
    }
    assert_eq!(factory_calls.load(Ordering::SeqCst), 1);
    {
        let (lock, condvar) = &*release;
        let mut open = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *open = true;
        condvar.notify_all();
    }
    for worker in workers {
        assert_eq!(worker.join().unwrap().unwrap(), "ready");
    }
    assert_eq!(factory_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn a_plugin_reads_only_its_declared_required_service() {
    let mut builder = RegistryBuilder::new();
    register_service(
        &mut builder,
        "test.svc",
        "test.service.v1",
        "declared-value",
    )
    .unwrap();
    builder
        .register_query::<ProbeQuery>(
            desc("test.probe", "test.probe.v1", &["test.service.v1"]),
            di_probe(|service| service.value.to_owned()),
        )
        .unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::project("p1").unwrap();
    assert_eq!(
        registry.invoke::<ProbeQuery>(scope, ()).unwrap(),
        "declared-value"
    );

    // A capability the descriptor does not declare cannot be read, even when it is registered.
    let mut builder = RegistryBuilder::new();
    register_service(&mut builder, "test.svc", "test.service.v1", "svc").unwrap();
    register_service(&mut builder, "test.aux", "test.aux.v1", "aux").unwrap();
    builder
        .register_query::<ProbeQuery>(
            desc("test.probe", "test.probe.v1", &["test.service.v1"]),
            |deps| {
                let _ = deps.required(&AUX_SERVICE)?;
                Ok(
                    Box::new(handler::<ProbeQuery, _>(|_call: &Call<'_, ProbeQuery>| {
                        Ok("never".to_owned())
                    })) as Box<dyn QueryHandler<ProbeQuery>>,
                )
            },
        )
        .unwrap();
    let registry = builder.build().unwrap();
    let error = registry.invoke::<ProbeQuery>(scope, ()).unwrap_err();
    match error {
        KernelError::Failed { plugin, cause } => {
            assert_eq!(plugin, "test.probe");
            assert!(
                cause.contains("did not declare required capability"),
                "{cause}"
            );
        }
        other => panic!("expected a failed activation, got {other:?}"),
    }
}

#[test]
fn failed_activation_blocks_dependents_until_an_explicit_retry() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let probe_built = Arc::new(AtomicUsize::new(0));
    let service_attempts = Arc::clone(&attempts);
    let probe_counter = Arc::clone(&probe_built);
    let mut builder = RegistryBuilder::new();
    builder
        .register_service::<TestService>(
            desc("test.svc", "test.service.v1", &[]),
            &TEST_SERVICE,
            move |_| {
                if service_attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    return Err("boom".to_owned());
                }
                Ok(TestService::new("recovered"))
            },
        )
        .unwrap();
    builder
        .register_query::<ProbeQuery>(
            desc("test.probe", "test.probe.v1", &["test.service.v1"]),
            move |deps| {
                probe_counter.fetch_add(1, Ordering::SeqCst);
                let service = deps.required(&TEST_SERVICE)?;
                let value = service.value;
                Ok(Box::new(handler::<ProbeQuery, _>(
                    move |_call: &Call<'_, ProbeQuery>| Ok(value.to_owned()),
                )) as Box<dyn QueryHandler<ProbeQuery>>)
            },
        )
        .unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::project("p1").unwrap();
    let error = registry.invoke::<ProbeQuery>(scope, ()).unwrap_err();
    match error {
        KernelError::Unavailable { plugin, reason } => {
            assert_eq!(plugin, "test.probe");
            assert!(
                reason.contains("required plugin `test.svc` failed: boom"),
                "{reason}"
            );
        }
        other => panic!("expected a blocked dependent, got {other:?}"),
    }
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    assert_eq!(probe_built.load(Ordering::SeqCst), 0);
    assert_eq!(
        registry.plugin_availability("test.svc").unwrap().state,
        AvailabilityState::Failed
    );
    assert_eq!(
        registry.plugin_availability("test.probe").unwrap().state,
        AvailabilityState::Blocked
    );
    assert!(!registry.read_availability::<ProbeQuery>().may_serve());

    // Repeated calls do not retry a failed dependency; the dependent never starts.
    let error = registry.invoke::<ProbeQuery>(scope, ()).unwrap_err();
    assert!(matches!(error, KernelError::Unavailable { .. }));
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    assert_eq!(probe_built.load(Ordering::SeqCst), 0);

    // Only an explicit retry allows another attempt.
    assert!(!registry.retry("test.probe"));
    assert!(!registry.retry("test.none"));
    assert!(registry.retry("test.svc"));
    assert!(!registry.retry("test.svc"));
    assert_eq!(
        registry.read_availability::<ProbeQuery>().state,
        AvailabilityState::Eligible
    );
    assert_eq!(
        registry.invoke::<ProbeQuery>(scope, ()).unwrap(),
        "recovered"
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(probe_built.load(Ordering::SeqCst), 1);
}

#[test]
fn handler_failures_are_classified_and_never_poison_the_plugin() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &[], move |_call| {
        match counter.fetch_add(1, Ordering::SeqCst) {
            0 => Err(CoreError::Internal("secret detail".into())),
            1 => Err(CoreError::FolderUntrusted),
            2 => Err(CoreError::NotFound("project".into())),
            _ => Ok("done".to_owned()),
        }
    })
    .unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::project("p1").unwrap();

    let first = registry.invoke::<ProbeQuery>(scope, ()).unwrap_err();
    match &first {
        KernelError::Failed { plugin, cause } => {
            assert_eq!(*plugin, "test.probe");
            assert_eq!(cause, "internal");
        }
        other => panic!("expected an internal failure, got {other:?}"),
    }
    assert_eq!(
        registry.read_availability::<ProbeQuery>().state,
        AvailabilityState::Ready
    );

    let second = registry.invoke::<ProbeQuery>(scope, ()).unwrap_err();
    assert!(matches!(
        &second,
        KernelError::Refused(CoreError::FolderUntrusted)
    ));
    assert!(!second.may_fall_back());
    let third = registry.invoke::<ProbeQuery>(scope, ()).unwrap_err();
    assert!(matches!(
        &third,
        KernelError::Refused(CoreError::NotFound(_))
    ));
    assert!(first.may_fall_back());

    assert_eq!(registry.invoke::<ProbeQuery>(scope, ()).unwrap(), "done");
    let observations = registry.observations();
    assert_eq!(observations.len(), 4);
    assert_eq!(observations[0].outcome, Outcome::Failed);
    assert_eq!(observations[0].cause.as_deref(), Some("internal"));
    assert!(!format!("{observations:?}").contains("secret detail"));
    assert_eq!(observations[1].outcome, Outcome::Refused);
    assert_eq!(observations[1].cause.as_deref(), Some("untrusted"));
    assert_eq!(observations[2].cause.as_deref(), Some("not_found"));
    assert_eq!(observations[3].outcome, Outcome::Ok);
    assert_eq!(observations[3].cause, None);
}

#[test]
fn disabled_or_blocked_plugins_leave_other_reads_available() {
    // Disabling one query leaves the other query working.
    let second_built = Arc::new(AtomicUsize::new(0));
    let second_counter = Arc::clone(&second_built);
    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &[], ok_probe()).unwrap();
    builder
        .register_query::<SecondQuery>(desc("test.second", "test.second.v1", &[]), move |_deps| {
            second_counter.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(handler::<SecondQuery, _>(
                |_call: &Call<'_, SecondQuery>| Ok("second".to_owned()),
            )) as Box<dyn QueryHandler<SecondQuery>>)
        })
        .unwrap();
    builder.disable("test.second");
    let registry = builder.build().unwrap();
    assert_eq!(
        registry.plugin_availability("test.second").unwrap().state,
        AvailabilityState::Disabled
    );
    assert!(!registry.read_availability::<SecondQuery>().may_serve());
    let scope = RequestScope::project("p1").unwrap();
    let error = registry.invoke::<SecondQuery>(scope, ()).unwrap_err();
    assert!(matches!(error, KernelError::Unavailable { .. }));
    assert_eq!(second_built.load(Ordering::SeqCst), 0);
    assert_eq!(registry.invoke::<ProbeQuery>(scope, ()).unwrap(), "p1");

    // Disabling a required provider blocks only its dependent.
    let probe_built = Arc::new(AtomicUsize::new(0));
    let probe_counter = Arc::clone(&probe_built);
    let mut builder = RegistryBuilder::new();
    register_service(&mut builder, "test.svc", "test.service.v1", "svc").unwrap();
    builder
        .register_query::<ProbeQuery>(
            desc("test.probe", "test.probe.v1", &["test.service.v1"]),
            move |_deps| {
                probe_counter.fetch_add(1, Ordering::SeqCst);
                Ok(
                    Box::new(handler::<ProbeQuery, _>(|_call: &Call<'_, ProbeQuery>| {
                        Ok("probe".to_owned())
                    })) as Box<dyn QueryHandler<ProbeQuery>>,
                )
            },
        )
        .unwrap();
    register_second(&mut builder, |_call| Ok("independent".to_owned())).unwrap();
    builder.disable("test.svc");
    let registry = builder.build().unwrap();
    assert_eq!(
        registry.plugin_availability("test.probe").unwrap().state,
        AvailabilityState::Blocked
    );
    let error = registry.invoke::<ProbeQuery>(scope, ()).unwrap_err();
    match error {
        KernelError::Unavailable { reason, .. } => {
            assert!(reason.contains("required plugin `test.svc`"), "{reason}");
            assert!(reason.contains("disabled"), "{reason}");
        }
        other => panic!("expected a blocked probe, got {other:?}"),
    }
    assert_eq!(probe_built.load(Ordering::SeqCst), 0);
    assert_eq!(
        registry.invoke::<SecondQuery>(scope, ()).unwrap(),
        "independent"
    );
}

#[test]
fn scope_mismatch_and_unregistered_queries_are_classified_for_fallback() {
    let empty = RegistryBuilder::new().build().unwrap();
    assert!(empty.plugins().is_empty());
    assert!(!empty.read_availability::<ProbeQuery>().may_serve());
    let scope = RequestScope::project("p1").unwrap();
    let error = empty.invoke::<ProbeQuery>(scope, ()).unwrap_err();
    match error {
        KernelError::Unavailable { reason, .. } => {
            assert!(reason.contains("no plugin provides"), "{reason}");
        }
        other => panic!("expected no provider, got {other:?}"),
    }
    assert!(empty.observations().is_empty());

    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &[], ok_probe()).unwrap();
    register_thread(&mut builder, |call| Ok(call.reader.id().to_owned())).unwrap();
    let registry = builder.build().unwrap();
    let thread_scope = RequestScope::thread("t1").unwrap();
    let wrong = registry.invoke::<ProbeQuery>(thread_scope, ()).unwrap_err();
    match wrong {
        KernelError::Failed { plugin, cause } => {
            assert_eq!(plugin, "test.probe");
            assert!(cause.contains("scope"), "{cause}");
        }
        other => panic!("expected a fallback-eligible scope failure, got {other:?}"),
    }
    let observation = registry.observations().pop().unwrap();
    assert_eq!(observation.outcome, Outcome::Failed);
    assert_eq!(observation.cause.as_deref(), Some("scope mismatch"));
    assert_eq!(
        registry.invoke::<ThreadQuery>(thread_scope, ()).unwrap(),
        "t1"
    );
    let wrong_thread = registry.invoke::<ThreadQuery>(scope, ()).unwrap_err();
    assert!(matches!(wrong_thread, KernelError::Failed { .. }));
    assert!(RequestScope::project("").is_err());
    assert!(RequestScope::thread("bad\nid").is_err());
}

#[test]
fn observations_are_bounded_and_never_carry_payloads() {
    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &[], |_call| Ok("payload-value".to_owned())).unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::project("p-observations").unwrap();
    for _ in 0..70 {
        assert_eq!(
            registry.invoke::<ProbeQuery>(scope, ()).unwrap(),
            "payload-value"
        );
    }
    let observations = registry.observations();
    assert_eq!(observations.len(), 64);
    for observation in &observations {
        assert_eq!(observation.plugin_id, "test.probe");
        assert_eq!(observation.plugin_version, "1.0.0");
        assert_eq!(observation.query_key, "test.probe.v1");
        assert_eq!(observation.scope, ScopeKind::Project);
        assert_eq!(observation.outcome, Outcome::Ok);
        assert_eq!(observation.cause, None);
    }
    let debug = format!("{observations:?}");
    assert!(!debug.contains("payload-value"));
    assert!(!debug.contains("p-observations"));
}

#[test]
fn device_scope_query_registers_and_invokes_through_kernel() {
    struct DeviceQuery;
    impl ReadQuery for DeviceQuery {
        const KEY: &'static str = "test.device.v1";
        const SCOPE: ScopeKind = ScopeKind::Device;
        type Input = ();
        type Output = String;
        type Reader<'a> = RequestScope<'a>;
    }
    let mut builder = RegistryBuilder::new();
    let d = KernelPluginDescriptor {
        scope: ScopeKind::Device,
        ..desc("test.device", DeviceQuery::KEY, &[])
    };
    builder
        .register_query::<DeviceQuery>(
            d,
            factory(|call: &Call<'_, DeviceQuery>| {
                Ok(format!(
                    "{}:{}",
                    call.reader.scope().kind().as_str(),
                    call.reader.scope().id()
                ))
            }),
        )
        .unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::device();
    assert_eq!(
        registry.invoke::<DeviceQuery>(scope, ()).unwrap(),
        "device:device"
    );
    assert_eq!(registry.observations()[0].scope, ScopeKind::Device);
}
