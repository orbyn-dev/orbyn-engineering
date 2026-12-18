//! Disposal, shutdown, cancellation and activation-versus-shutdown ordering.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::*;
use crate::error::Result;

const TRACKED: ServiceKey<TrackedService> = ServiceKey::new("test.tracked.v1");

struct TrackedService {
    log: Log,
}

impl Drop for TrackedService {
    fn drop(&mut self) {
        note(&self.log, "drop:service");
    }
}

struct TrackedHandler {
    log: Log,
}

impl QueryHandler<ProbeQuery> for TrackedHandler {
    fn read(&self, _call: Call<'_, ProbeQuery>) -> Result<String> {
        note(&self.log, "read:query");
        Ok("tracked".to_owned())
    }
}

impl Drop for TrackedHandler {
    fn drop(&mut self) {
        note(&self.log, "drop:query");
    }
}

struct DropLogHandler {
    log: Log,
}

impl QueryHandler<ProbeQuery> for DropLogHandler {
    fn read(&self, _call: Call<'_, ProbeQuery>) -> Result<String> {
        note(&self.log, "read:handler");
        Ok("activated".to_owned())
    }
}

impl Drop for DropLogHandler {
    fn drop(&mut self) {
        note(&self.log, "drop:handler");
    }
}

fn note(log: &Log, entry: &'static str) {
    log.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(entry);
}

#[test]
fn shutdown_disposes_in_reverse_dependency_order_and_is_idempotent() {
    let log = log();
    let mut builder = RegistryBuilder::new();
    // The dependent is registered BEFORE its dependency, so disposal order must come from the
    // dependency graph, not registration order.
    let query_log = Arc::clone(&log);
    let service_log = Arc::clone(&log);
    builder
        .register_query::<ProbeQuery>(
            desc("test.query", "test.probe.v1", &["test.tracked.v1"]),
            move |deps| {
                let service = deps.required(&TRACKED)?;
                note(&query_log, "build:query");
                Ok(Box::new(TrackedHandler {
                    log: service.log.clone(),
                }) as Box<dyn QueryHandler<ProbeQuery>>)
            },
        )
        .unwrap();
    builder
        .register_service::<TrackedService>(
            desc("test.service", "test.tracked.v1", &[]),
            &TRACKED,
            move |_| {
                note(&service_log, "build:service");
                Ok(TrackedService {
                    log: Arc::clone(&service_log),
                })
            },
        )
        .unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::project("p1").unwrap();
    assert_eq!(
        registry.invoke::<ProbeQuery>(&scope, &(), ()).unwrap(),
        "tracked"
    );
    assert_eq!(
        entries(&log),
        vec!["build:service", "build:query", "read:query"]
    );

    registry.shutdown();
    assert_eq!(
        entries(&log),
        vec![
            "build:service",
            "build:query",
            "read:query",
            "drop:query",
            "drop:service"
        ]
    );
    assert_eq!(
        registry.read_availability::<ProbeQuery>().state,
        AvailabilityState::Stopped
    );
    assert_eq!(
        registry.plugin_availability("test.service").unwrap().state,
        AvailabilityState::Stopped
    );
    let error = registry.invoke::<ProbeQuery>(&scope, &(), ()).unwrap_err();
    assert!(matches!(error, KernelError::Unavailable { .. }));
    registry.shutdown();
    drop(registry);
    assert_eq!(
        entries(&log).len(),
        5,
        "each instance is disposed exactly once"
    );
}

#[test]
fn dropping_the_registry_also_disposes_instances_once() {
    let log = log();
    let query_log = Arc::clone(&log);
    let service_log = Arc::clone(&log);
    let mut builder = RegistryBuilder::new();
    builder
        .register_query::<ProbeQuery>(
            desc("test.query", "test.probe.v1", &["test.tracked.v1"]),
            move |deps| {
                let service = deps.required(&TRACKED)?;
                Ok(Box::new(TrackedHandler {
                    log: Arc::clone(&service.log),
                }) as Box<dyn QueryHandler<ProbeQuery>>)
            },
        )
        .unwrap();
    builder
        .register_service::<TrackedService>(
            desc("test.service", "test.tracked.v1", &[]),
            &TRACKED,
            move |_| {
                Ok(TrackedService {
                    log: Arc::clone(&service_log),
                })
            },
        )
        .unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::project("p1").unwrap();
    registry.invoke::<ProbeQuery>(&scope, &(), ()).unwrap();
    drop(registry);
    assert_eq!(
        entries(&query_log),
        vec!["read:query", "drop:query", "drop:service"]
    );
}

#[test]
fn a_call_in_flight_during_shutdown_is_cancelled_and_its_value_discarded() {
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let entered = Arc::new(Mutex::new(entered_tx));
    let entered_handler = Arc::clone(&entered);
    let (park_tx, park_rx) = mpsc::channel::<()>();
    let park = Arc::new(Mutex::new(park_rx));
    let observed_cancel = Arc::new(AtomicBool::new(false));
    let observed_handler = Arc::clone(&observed_cancel);
    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &[], move |call| {
        let _ = entered_handler
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .send(());
        loop {
            if call.cancel.is_cancelled() {
                observed_handler.store(true, Ordering::SeqCst);
                return Ok("late-value".to_owned());
            }
            let receiver = park
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match receiver.recv_timeout(Duration::from_millis(5)) {
                Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Ok("released".to_owned());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    })
    .unwrap();
    let registry = Arc::new(builder.build().unwrap());
    let worker = {
        let registry = Arc::clone(&registry);
        thread::spawn(move || {
            let scope = RequestScope::project("p-cancel").unwrap();
            registry.invoke::<ProbeQuery>(&scope, &(), ())
        })
    };
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the handler started");
    registry.shutdown();
    let result = worker.join().unwrap();
    match result {
        Err(KernelError::Cancelled { plugin }) => assert_eq!(plugin, "test.probe"),
        other => panic!("expected the in-flight value to be discarded, got {other:?}"),
    }
    assert!(
        observed_cancel.load(Ordering::SeqCst),
        "the handler must see the cancellation token during disposal"
    );
    let observations = registry.observations();
    assert_eq!(observations.last().unwrap().outcome, Outcome::Cancelled);
    assert_eq!(observations.last().unwrap().cause, None);
    drop(park_tx);
}

#[test]
fn shutdown_during_activation_never_publishes_the_instance() {
    let log = log();
    let handler_log = Arc::clone(&log);
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let entered = Arc::new(Mutex::new(entered_tx));
    let entered_factory = Arc::clone(&entered);
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let release_factory = Arc::clone(&release);
    let mut builder = RegistryBuilder::new();
    builder
        .register_query::<ProbeQuery>(desc("test.probe", "test.probe.v1", &[]), move |_deps| {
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
            Ok(Box::new(DropLogHandler {
                log: Arc::clone(&handler_log),
            }) as Box<dyn QueryHandler<ProbeQuery>>)
        })
        .unwrap();
    let registry = Arc::new(builder.build().unwrap());
    let worker = {
        let registry = Arc::clone(&registry);
        thread::spawn(move || {
            let scope = RequestScope::project("p-start").unwrap();
            registry.invoke::<ProbeQuery>(&scope, &(), ())
        })
    };
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("activation started");
    let r = Arc::clone(&registry);
    let sd = thread::spawn(move || r.shutdown());
    while !registry.is_closing() {
        thread::yield_now();
    }
    {
        let (lock, condvar) = &*release;
        let mut open = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *open = true;
        condvar.notify_all();
    }
    let result = worker.join().unwrap();
    sd.join().unwrap();
    match result {
        Err(KernelError::Unavailable { plugin, reason }) => {
            assert_eq!(plugin, "test.probe");
            assert!(reason.contains("shut down"), "{reason}");
        }
        other => panic!("expected the shutdown to refuse the activation, got {other:?}"),
    }
    // The instance built during shutdown was dropped and its handler was never called.
    assert_eq!(entries(&log), vec!["drop:handler"]);
    assert_eq!(
        registry.read_availability::<ProbeQuery>().state,
        AvailabilityState::Stopped
    );
    let observations = registry.observations();
    assert_eq!(observations.last().unwrap().outcome, Outcome::Unavailable);
}

const MID: ServiceKey<MidService> = ServiceKey::new("test.mid.v1");

struct MidService {
    log: Log,
    _base: Arc<TrackedService>,
}

impl Drop for MidService {
    fn drop(&mut self) {
        note(&self.log, "drop:mid");
    }
}

#[test]
fn a_three_level_chain_disposes_from_the_dependent_down_to_the_base() {
    let log = log();
    let query_log = Arc::clone(&log);
    let mid_log = Arc::clone(&log);
    let base_log = Arc::clone(&log);
    let mut builder = RegistryBuilder::new();
    // Registered top-down; disposal must still be query -> mid -> base.
    builder
        .register_query::<ProbeQuery>(
            desc("test.query", "test.probe.v1", &["test.mid.v1"]),
            move |deps| {
                let mid = deps.required(&MID)?;
                note(&query_log, "build:query");
                Ok(Box::new(TrackedHandler {
                    log: Arc::clone(&mid.log),
                }) as Box<dyn QueryHandler<ProbeQuery>>)
            },
        )
        .unwrap();
    builder
        .register_service::<MidService>(
            desc("test.mid", "test.mid.v1", &["test.tracked.v1"]),
            &MID,
            move |deps| {
                let base = deps.required(&TRACKED)?;
                note(&mid_log, "build:mid");
                Ok(MidService {
                    log: Arc::clone(&mid_log),
                    _base: base,
                })
            },
        )
        .unwrap();
    builder
        .register_service::<TrackedService>(
            desc("test.base", "test.tracked.v1", &[]),
            &TRACKED,
            move |_| {
                note(&base_log, "build:base");
                Ok(TrackedService {
                    log: Arc::clone(&base_log),
                })
            },
        )
        .unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::project("p-chain").unwrap();
    assert_eq!(
        registry.invoke::<ProbeQuery>(&scope, &(), ()).unwrap(),
        "tracked"
    );
    assert_eq!(
        entries(&log),
        vec!["build:base", "build:mid", "build:query", "read:query"]
    );
    let reports = registry.plugins();
    assert_eq!(
        reports
            .iter()
            .find(|report| report.descriptor.id == "test.base")
            .unwrap()
            .availability
            .state,
        AvailabilityState::Ready
    );
    registry.shutdown();
    assert_eq!(
        entries(&log),
        vec![
            "build:base",
            "build:mid",
            "build:query",
            "read:query",
            "drop:query",
            "drop:mid",
            "drop:service",
        ]
    );
}

#[test]
fn shutdown_wakes_queued_activation_waiters() {
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let entered = Arc::new(Mutex::new(entered_tx));
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let release_factory = Arc::clone(&release);
    let mut builder = RegistryBuilder::new();
    builder
        .register_query::<ProbeQuery>(desc("test.probe", "test.probe.v1", &[]), move |_deps| {
            let _ = entered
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
                Box::new(handler::<ProbeQuery, _>(|_call| Ok("ready".to_owned())))
                    as Box<dyn QueryHandler<ProbeQuery>>,
            )
        })
        .unwrap();
    let registry = Arc::new(builder.build().unwrap());
    let (result_tx, result_rx) = mpsc::channel();
    let first = {
        let registry = Arc::clone(&registry);
        let tx = result_tx.clone();
        thread::spawn(move || {
            let scope = RequestScope::project("p-queued").unwrap();
            let _ = tx.send(registry.invoke::<ProbeQuery>(&scope, &(), ()));
        })
    };
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("activation should start");
    let second = {
        let registry = Arc::clone(&registry);
        let tx = result_tx.clone();
        thread::spawn(move || {
            let scope = RequestScope::project("p-queued").unwrap();
            let _ = tx.send(registry.invoke::<ProbeQuery>(&scope, &(), ()));
        })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while registry.waiters_for_test("test.probe") < 1 {
        assert!(
            Instant::now() < deadline,
            "the second caller should queue on the shared activation"
        );
        thread::yield_now();
    }
    let r = Arc::clone(&registry);
    let sd = thread::spawn(move || r.shutdown());
    let second_result = result_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("shutdown must wake a queued waiter");
    assert!(
        matches!(second_result, Err(KernelError::Unavailable { ref reason, .. }) if reason.contains("shut down")),
        "the queued waiter must stop: {second_result:?}"
    );
    {
        let (lock, condvar) = &*release;
        let mut open = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *open = true;
        condvar.notify_all();
    }
    let first_result = result_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the activating caller must finish after shutdown");
    assert!(
        matches!(first_result, Err(KernelError::Unavailable { ref reason, .. }) if reason.contains("shut down")),
        "the in-flight activation must stop: {first_result:?}"
    );
    first.join().unwrap();
    second.join().unwrap();
    sd.join().unwrap();
    assert_eq!(
        registry.read_availability::<ProbeQuery>().state,
        AvailabilityState::Stopped
    );
}
