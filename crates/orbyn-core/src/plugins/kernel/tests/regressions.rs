//! Regression tests for the failure paths the lifecycle review called out: classification,
//! factory and handler panics, refusal-versus-cancellation ordering, kind confusion, bounded
//! causes and retry scope.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::*;
use crate::error::CoreError;

#[test]
fn classification_covers_every_fallback_and_refusal_arm() {
    use super::super::access::{failure_class, refusal_class};

    let internal = [
        (CoreError::Internal("x".into()), "internal"),
        (
            CoreError::Store(rusqlite::Error::QueryReturnedNoRows),
            "store",
        ),
        (CoreError::Io(std::io::Error::other("x")), "io"),
        (
            CoreError::Json(serde_json::from_str::<i32>("x").unwrap_err()),
            "json",
        ),
        (CoreError::Unreadable("x".into()), "unreadable"),
        (
            CoreError::StoredDataDamaged("x".into()),
            "stored_data_damaged",
        ),
    ];
    for (error, class) in internal {
        assert_eq!(failure_class(&error), Some(class), "{error:?}");
    }
    let refusals = [
        (CoreError::FolderUntrusted, "untrusted"),
        (CoreError::FolderUntrustedInit, "untrusted"),
        (CoreError::FolderUntrustedFiles, "untrusted"),
        (CoreError::NotFound("x".into()), "not_found"),
        (CoreError::Invalid("x".into()), "invalid"),
        (CoreError::Stale("x".into()), "stale"),
        (CoreError::PolicyDenied("x".into()), "policy_denied"),
        (CoreError::Unsupported("x".into()), "unsupported"),
    ];
    for (error, class) in refusals {
        assert_eq!(failure_class(&error), None, "{error:?}");
        assert_eq!(refusal_class(&error), class, "{error:?}");
    }
    assert_eq!(refusal_class(&CoreError::WorkspaceRequired), "refused");
}

#[test]
fn a_panicking_factory_fails_the_plugin_and_wakes_waiters() {
    let entered = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let (entered_factory, release_factory) = (Arc::clone(&entered), Arc::clone(&release));
    let mut builder = RegistryBuilder::new();
    builder
        .register_query::<ProbeQuery>(desc("test.probe", "test.probe.v1", &[]), move |_deps| {
            entered_factory.wait();
            release_factory.wait();
            panic!("factory bug");
        })
        .unwrap();
    let registry = Arc::new(builder.build().unwrap());
    let (result_tx, result_rx) = mpsc::channel();
    let first = {
        let registry = Arc::clone(&registry);
        let tx = result_tx.clone();
        thread::spawn(move || {
            let scope = RequestScope::project("p-panic").unwrap();
            let _ = tx.send(registry.invoke::<ProbeQuery>(&scope, &(), ()));
        })
    };
    entered.wait();
    let second = {
        let registry = Arc::clone(&registry);
        let tx = result_tx.clone();
        thread::spawn(move || {
            let scope = RequestScope::project("p-panic").unwrap();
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
    release.wait();
    for _ in 0..2 {
        let result = result_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("a waiter must wake after the factory panic");
        match result {
            Err(KernelError::Failed { plugin, cause }) => {
                assert_eq!(plugin, "test.probe");
                assert!(cause.contains("panicked"), "{cause}");
            }
            other => panic!("expected a failed activation, got {other:?}"),
        }
    }
    first.join().unwrap();
    second.join().unwrap();
    assert_eq!(
        registry.plugin_availability("test.probe").unwrap().state,
        AvailabilityState::Failed
    );
    assert!(registry.retry("test.probe"));
    assert!(!registry.retry("test.probe"));
}

#[test]
fn a_panicking_dependency_fails_the_parent_without_wedging() {
    let mut builder = RegistryBuilder::new();
    builder
        .register_service::<TestService>(
            desc("test.svc", "test.service.v1", &[]),
            &TEST_SERVICE,
            |_| panic!("service factory bug"),
        )
        .unwrap();
    register_probe(&mut builder, &["test.service.v1"], ok_probe()).unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::project("p-dep-panic").unwrap();
    let error = registry.invoke::<ProbeQuery>(&scope, &(), ()).unwrap_err();
    match error {
        KernelError::Unavailable { plugin, reason } => {
            assert_eq!(plugin, "test.probe");
            assert!(
                reason.contains("required plugin `test.svc` failed"),
                "{reason}"
            );
            assert!(reason.contains("panicked"), "{reason}");
        }
        other => panic!("expected a blocked parent, got {other:?}"),
    }
    assert_eq!(
        registry.plugin_availability("test.svc").unwrap().state,
        AvailabilityState::Failed
    );
    assert_eq!(
        registry.plugin_availability("test.probe").unwrap().state,
        AvailabilityState::Blocked
    );
    assert!(registry.retry("test.svc"));
    assert!(!registry.retry("test.probe"));
}

#[test]
fn a_refusal_survives_cancellation_and_is_never_converted_to_cancelled() {
    struct RefusingHandler {
        entered: Arc<Mutex<mpsc::Sender<()>>>,
        release: Arc<Mutex<mpsc::Receiver<()>>>,
    }
    impl QueryHandler<ProbeQuery> for RefusingHandler {
        fn read(&self, _call: Call<'_, ProbeQuery>) -> crate::error::Result<String> {
            let _ = self
                .entered
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .send(());
            let _ = self
                .release
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .recv_timeout(Duration::from_secs(10));
            Err(CoreError::FolderUntrusted)
        }
    }
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let entered = Arc::new(Mutex::new(entered_tx));
    let release = Arc::new(Mutex::new(release_rx));
    let mut builder = RegistryBuilder::new();
    builder
        .register_query::<ProbeQuery>(desc("test.probe", "test.probe.v1", &[]), move |_deps| {
            Ok(Box::new(RefusingHandler {
                entered: Arc::clone(&entered),
                release: Arc::clone(&release),
            }) as Box<dyn QueryHandler<ProbeQuery>>)
        })
        .unwrap();
    let registry = Arc::new(builder.build().unwrap());
    let worker = {
        let registry = Arc::clone(&registry);
        thread::spawn(move || {
            let scope = RequestScope::project("p-refusal-cancel").unwrap();
            registry.invoke::<ProbeQuery>(&scope, &(), ())
        })
    };
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the handler started");
    let r = Arc::clone(&registry);
    let sd = thread::spawn(move || r.shutdown());
    while !registry.is_closing() {
        thread::yield_now();
    }
    release_tx.send(()).unwrap();
    sd.join().unwrap();
    let result = worker.join().unwrap();
    assert!(
        matches!(
            result,
            Err(KernelError::Refused(CoreError::FolderUntrusted))
        ),
        "a refusal must surface unchanged even after shutdown cancels the call: {result:?}"
    );
    let observation = registry.observations().pop().unwrap();
    assert_eq!(observation.outcome, Outcome::Refused);
    assert_eq!(observation.cause.as_deref(), Some("untrusted"));
}

#[test]
fn a_panicking_handler_is_isolated_and_the_plugin_stays_ready() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = Arc::clone(&calls);
    let mut builder = RegistryBuilder::new();
    register_probe(&mut builder, &[], move |_call| {
        if handler_calls.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("handler bug");
        }
        Ok("recovered".to_owned())
    })
    .unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::project("p-handler-panic").unwrap();
    match registry.invoke::<ProbeQuery>(&scope, &(), ()).unwrap_err() {
        KernelError::Failed { plugin, cause } => {
            assert_eq!(plugin, "test.probe");
            assert!(cause.contains("panicked"), "{cause}");
        }
        other => panic!("expected a failed handler, got {other:?}"),
    }
    assert_eq!(
        registry.plugin_availability("test.probe").unwrap().state,
        AvailabilityState::Ready
    );
    assert_eq!(
        registry.invoke::<ProbeQuery>(&scope, &(), ()).unwrap(),
        "recovered"
    );
    let observations = registry.observations();
    assert_eq!(observations[0].outcome, Outcome::Failed);
    assert_eq!(observations[1].outcome, Outcome::Ok);
}

#[test]
fn services_never_satisfy_read_queries() {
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
    assert_eq!(
        registry.read_availability::<ProbeQuery>().state,
        AvailabilityState::Unavailable
    );
    let scope = RequestScope::project("p-kind").unwrap();
    assert!(matches!(
        registry.invoke::<ProbeQuery>(&scope, &(), ()),
        Err(KernelError::Unavailable { .. })
    ));
    assert!(registry.observations().is_empty());
}

#[test]
fn factory_causes_are_bounded_before_they_reach_state_and_observations() {
    let long = format!("SECRET-{}", "x".repeat(500));
    let mut builder = RegistryBuilder::new();
    builder
        .register_query::<ProbeQuery>(desc("test.probe", "test.probe.v1", &[]), move |_deps| {
            Err(long.clone())
        })
        .unwrap();
    let registry = builder.build().unwrap();
    let scope = RequestScope::project("p-cause").unwrap();
    match registry.invoke::<ProbeQuery>(&scope, &(), ()).unwrap_err() {
        KernelError::Failed { cause, .. } => {
            assert!(cause.chars().count() <= 160, "{}", cause.chars().count());
            assert!(cause.ends_with('…'), "{cause}");
            assert!(!cause.contains(&"x".repeat(200)));
        }
        other => panic!("expected a failed activation, got {other:?}"),
    }
    let leaked = |text: &str| text.contains(&"x".repeat(200));
    let observed = registry.observations().pop().unwrap().cause.unwrap();
    assert!(observed.chars().count() <= 160 && !leaked(&observed));
    let reason = registry
        .plugin_availability("test.probe")
        .unwrap()
        .reason
        .unwrap();
    assert!(reason.chars().count() <= 160 && !leaked(&reason));
}

#[test]
fn per_request_cancel_deadlines_and_concurrent_shutdown_barrier() {
    struct DropFlag(Arc<AtomicBool>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let ((etx, erx), (rtx, rrx)) = (mpsc::channel(), mpsc::channel());
    let (e, r) = (Arc::new(Mutex::new(etx)), Arc::new(Mutex::new(rrx)));
    let dropped = Arc::new(AtomicBool::new(false));
    let d = Arc::clone(&dropped);
    let mut b = RegistryBuilder::new();
    b.register_query::<ProbeQuery>(desc("test.probe", "test.probe.v1", &[]), move |_| {
        let (flag, e, r) = (DropFlag(Arc::clone(&d)), Arc::clone(&e), Arc::clone(&r));
        Ok(Box::new(handler::<ProbeQuery, _>(move |call| {
            let _flag = &flag;
            match call.scope.id() {
                "p-cancel" => {
                    let _ = e.lock().unwrap().send(());
                    while !call.cancel.is_cancelled() {
                        thread::yield_now();
                    }
                    Ok("late".into())
                }
                "p-refuse" => {
                    while !call.cancel.is_timed_out() {
                        thread::yield_now();
                    }
                    Err(CoreError::FolderUntrusted)
                }
                "p-park" => {
                    let _ = e.lock().unwrap().send(());
                    let _ = r.lock().unwrap().recv_timeout(Duration::from_secs(10));
                    Ok("done".into())
                }
                id => Ok(id.to_owned()),
            }
        })) as Box<dyn QueryHandler<ProbeQuery>>)
    })
    .unwrap();
    let reg = Arc::new(b.build().unwrap());
    fn call(
        r: &Registry,
        id: &str,
        cancel: Option<&CancelToken>,
        deadline: Option<Instant>,
    ) -> std::result::Result<String, KernelError> {
        let s = RequestScope::project(id).unwrap();
        let o = CallOptions { cancel, deadline };
        r.invoke_with::<ProbeQuery>(&s, &(), (), o)
    }
    let (tok, rc) = (CancelToken::new(), Arc::clone(&reg));
    let tc = tok.clone();
    let w = thread::spawn(move || call(&rc, "p-cancel", Some(&tc), None));
    erx.recv_timeout(Duration::from_secs(10)).unwrap();
    tok.cancel();
    assert!(matches!(
        w.join().unwrap(),
        Err(KernelError::Cancelled { .. })
    ));
    assert_eq!(call(&reg, "p-ok", None, None).unwrap(), "p-ok");
    let past = Some(Instant::now() - Duration::from_millis(1));
    let err = call(&reg, "p-ok", None, past).unwrap_err();
    assert!(matches!(err, KernelError::TimedOut { .. }) && err.may_fall_back());
    assert_eq!(
        reg.observations().last().unwrap().outcome,
        Outcome::TimedOut
    );
    let soon = Some(Instant::now() + Duration::from_millis(50));
    let err = call(&reg, "p-refuse", None, soon).unwrap_err();
    assert!(matches!(
        err,
        KernelError::Refused(CoreError::FolderUntrusted)
    ));
    assert!(!err.may_fall_back());
    let rp = Arc::clone(&reg);
    let w = thread::spawn(move || call(&rp, "p-park", None, None));
    erx.recv_timeout(Duration::from_secs(10)).unwrap();
    let (dtx, drx) = mpsc::channel();
    let sd = || {
        let (r, d, tx) = (Arc::clone(&reg), Arc::clone(&dropped), dtx.clone());
        thread::spawn(move || {
            r.shutdown();
            let _ = tx.send(d.load(Ordering::SeqCst));
        })
    };
    let (s1, s2) = (sd(), sd());
    while !reg.is_closing() {
        thread::yield_now();
    }
    assert!(drx.try_recv().is_err() && !dropped.load(Ordering::SeqCst));
    rtx.send(()).unwrap();
    assert!(matches!(
        w.join().unwrap(),
        Err(KernelError::Cancelled { .. })
    ));
    assert!(drx.recv_timeout(Duration::from_secs(10)).unwrap());
    assert!(drx.recv_timeout(Duration::from_secs(10)).unwrap());
    s1.join().unwrap();
    s2.join().unwrap();
}
