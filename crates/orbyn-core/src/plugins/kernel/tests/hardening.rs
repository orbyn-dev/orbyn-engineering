//! Contract tests for activation during shutdown and the panic-free Drop requirement.

use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::*;
use crate::error::Result;

const DEP_SERVICE: ServiceKey<DepService> = ServiceKey::new("test.dep.v1");

struct DepService {
    log: Log,
}

impl Drop for DepService {
    fn drop(&mut self) {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push("drop:service");
    }
}

#[test]
fn shutdown_during_dependency_activation_refuses_the_dependent_and_drops_the_dependency() {
    let log = log();
    let service_log = Arc::clone(&log);
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let entered = Arc::new(Mutex::new(entered_tx));
    let entered_factory = Arc::clone(&entered);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release = Arc::new(Mutex::new(release_rx));
    let release_factory = Arc::clone(&release);
    let mut builder = RegistryBuilder::new();
    builder
        .register_query::<ProbeQuery>(
            desc("test.query", "test.probe.v1", &["test.dep.v1"]),
            move |deps| {
                let _service = deps.required(&DEP_SERVICE)?;
                Ok(Box::new(handler::<ProbeQuery, _>(
                    |_call| Ok("unexpected".to_owned()),
                )) as Box<dyn QueryHandler<ProbeQuery>>)
            },
        )
        .unwrap();
    builder
        .register_service::<DepService>(
            desc("test.service", "test.dep.v1", &[]),
            &DEP_SERVICE,
            move |_| {
                let _ = entered_factory
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .send(());
                let _ = release_factory
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .recv_timeout(Duration::from_secs(10));
                Ok(DepService {
                    log: Arc::clone(&service_log),
                })
            },
        )
        .unwrap();
    let registry = Arc::new(builder.build().unwrap());
    let worker = {
        let registry = Arc::clone(&registry);
        thread::spawn(move || {
            let scope = RequestScope::project("p-dep-shutdown").unwrap();
            registry.invoke::<ProbeQuery>(scope, ())
        })
    };
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the dependency factory started");
    let sd = {
        let registry = Arc::clone(&registry);
        thread::spawn(move || registry.shutdown())
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !registry.is_closing() {
        assert!(
            Instant::now() < deadline,
            "shutdown should close admissions before waiting for the blocked activation"
        );
        thread::yield_now();
    }
    release_tx.send(()).unwrap();
    let result = worker.join().unwrap();
    match result {
        Err(KernelError::Unavailable { plugin, reason }) => {
            assert_eq!(plugin, "test.query");
            assert!(reason.contains("shut down"), "{reason}");
        }
        other => panic!("expected the dependent to be refused after shutdown, got {other:?}"),
    }
    sd.join().unwrap();
    // The dependency was built during shutdown and dropped; the dependent's factory never ran.
    assert_eq!(entries(&log), vec!["drop:service"]);
    assert_eq!(
        registry.read_availability::<ProbeQuery>().state,
        AvailabilityState::Stopped
    );
    assert_eq!(
        registry.plugin_availability("test.service").unwrap().state,
        AvailabilityState::Stopped
    );
}

struct PanickingDropHandler;

impl QueryHandler<ProbeQuery> for PanickingDropHandler {
    fn read(&self, _call: Call<'_, ProbeQuery>) -> Result<String> {
        Ok("built".to_owned())
    }
}

impl Drop for PanickingDropHandler {
    fn drop(&mut self) {
        panic!("drop contract test panic");
    }
}

#[test]
fn a_panicking_drop_is_not_caught_and_leaves_the_registry_stopped() {
    let mut builder = RegistryBuilder::new();
    builder
        .register_query::<ProbeQuery>(desc("test.probe", "test.probe.v1", &[]), |_deps| {
            Ok(Box::new(PanickingDropHandler) as Box<dyn QueryHandler<ProbeQuery>>)
        })
        .unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::project("p-drop-panic").unwrap();
    registry.invoke::<ProbeQuery>(scope, ()).unwrap();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| registry.shutdown()));
    assert!(
        panicked.is_err(),
        "the documented Drop contract leaves a panicking destructor uncaught"
    );
    assert_eq!(
        registry.read_availability::<ProbeQuery>().state,
        AvailabilityState::Stopped
    );
    assert_eq!(
        registry.plugin_availability("test.probe").unwrap().state,
        AvailabilityState::Stopped
    );
    // A stopped registry stays idempotent and refuses further calls instead of deadlocking.
    registry.shutdown();
    assert!(matches!(
        registry.invoke::<ProbeQuery>(scope, ()),
        Err(KernelError::Unavailable { .. })
    ));
}
