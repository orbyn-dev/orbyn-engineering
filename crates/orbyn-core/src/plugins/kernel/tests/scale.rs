//! Env-gated synthetic scalability checks for the compiled Kernel (not part of normal suites).
//!
//! Run with:
//! `ORBYN_KERNEL_SCALE=1 cargo test -p orbyn-core --lib plugins::kernel::tests::scale -- --nocapture --test-threads=1`
//!
//! Graphs, factories and the synthetic service live in `scale_support.rs`; this file owns the matrix,
//! invariants (lazy activation, reverse-order disposal), failure/recovery and concurrency cases.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use super::scale_support::*;
use super::*;
use crate::plugins::kernel::{KernelError, QueryHandler};

#[test]
fn synthetic_scale_matrix() {
    if !matches!(
        std::env::var("ORBYN_KERNEL_SCALE").as_deref(),
        Ok("1" | "true" | "yes")
    ) {
        return;
    }
    println!(
        "note: debug test profile; relative scaling and shape are the signal, absolute times are inflated."
    );

    // 1. Registry construction and lazy lookup across flat capability counts.
    for n in [10usize, 50, 100, 500, 1000] {
        let graph = Graph::flat(n);
        let mut samples = Vec::new();
        let mut built = None;
        for _ in 0..20 {
            let started = Instant::now();
            let value = build_graph(&graph, Fail::None, false).unwrap();
            samples.push(started.elapsed());
            built = Some(value);
        }
        summarize(&format!("build flat n={n}"), &mut samples);
        let built = built.unwrap();
        assert_eq!(
            built.factories.load(Ordering::SeqCst),
            0,
            "build must not run any factory"
        );
        let started = Instant::now();
        let _ = activate(&built).unwrap();
        let first_invoke = started.elapsed();
        println!(
            "lazy flat n={n}: first invoke={:.1}us service_factories_started={} (query handlers are not counted)",
            first_invoke.as_secs_f64() * 1e6,
            built.factories.load(Ordering::SeqCst)
        );
        assert_eq!(
            built.factories.load(Ordering::SeqCst),
            0,
            "flat root has no service deps"
        );
        measure(&format!("invoke flat n={n}"), 1000, || {
            activate(&built).unwrap()
        });
        assert_eq!(
            built.factories.load(Ordering::SeqCst),
            0,
            "repeated invoke never re-activates"
        );
    }

    // 2. Wide dependency graph (10 + 100 + 1000 = 1,110 capabilities), activation and disposal.
    print_rss("rss before wide graph");
    let wide = Graph::wide(10, 3);
    let mut build_samples = Vec::new();
    let mut wide_built = None;
    for _ in 0..10 {
        let started = Instant::now();
        let value = build_graph(&wide, Fail::None, true).unwrap();
        build_samples.push(started.elapsed());
        wide_built = Some(value);
    }
    summarize(
        "build wide 10x10x10 (1110 services + query)",
        &mut build_samples,
    );
    let wide_built = wide_built.unwrap();
    print_rss("rss after wide graph build");
    let started = Instant::now();
    assert_eq!(activate(&wide_built).unwrap(), 1);
    println!(
        "wide activation: {:.1}ms service_factories_started={} (expected 1110 services; query handlers not counted)",
        started.elapsed().as_secs_f64() * 1e3,
        wide_built.factories.load(Ordering::SeqCst)
    );
    assert_eq!(wide_built.factories.load(Ordering::SeqCst), wide.n);
    let started = Instant::now();
    let state = wide_built.registry.read_availability::<ScaleQuery>().state;
    println!(
        "wide read_availability after activation: {state:?} in {:.1}us",
        started.elapsed().as_secs_f64() * 1e6
    );
    let started = Instant::now();
    let leaf = wide_built.registry.plugin_availability("scale.plugin.1099");
    println!(
        "wide plugin_availability leaf (linear scan): {:?} in {:.1}us",
        leaf.map(|a| a.state),
        started.elapsed().as_secs_f64() * 1e6
    );
    measure("invoke wide 1110", 1000, || activate(&wide_built).unwrap());
    let started = Instant::now();
    wide_built.registry.shutdown();
    println!(
        "wide disposal: {:.1}ms dropped={}",
        started.elapsed().as_secs_f64() * 1e3,
        wide_built.drops.lock().unwrap().len()
    );
    assert_eq!(wide_built.drops.lock().unwrap().len(), wide.n);
    print_rss("rss after wide shutdown");

    // 3. Long dependency chains: activation, repeated reads, reverse-order disposal.
    // The root query adds one level, so `MAX_DEPENDENCY_DEPTH - 1` services is the deepest chain.
    let max_chain = crate::plugins::kernel::builder::MAX_DEPENDENCY_DEPTH - 1;
    for k in [10usize, 32, max_chain] {
        let graph = Graph::chain(k);
        let mut samples = Vec::new();
        for _ in 0..10 {
            let started = Instant::now();
            let built = build_graph(&graph, Fail::None, false).unwrap();
            samples.push(started.elapsed());
            assert_eq!(
                built
                    .registry
                    .plugin_availability("scale.plugin.0")
                    .unwrap()
                    .state,
                AvailabilityState::Eligible
            );
        }
        summarize(&format!("build chain k={k}"), &mut samples);
        // Deep activation recurses; run on a generous stack so depth is measured, not the test stack.
        let built = build_graph(&graph, Fail::None, true).unwrap();
        let outcome = thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn(move || {
                let started = Instant::now();
                let value = activate(&built).unwrap();
                let activation = started.elapsed();
                let started = Instant::now();
                built.registry.shutdown();
                let disposal = started.elapsed();
                let dropped = built.drops.lock().unwrap().clone();
                (
                    value,
                    activation,
                    disposal,
                    dropped,
                    built.factories.load(Ordering::SeqCst),
                )
            })
            .unwrap()
            .join()
            .unwrap();
        println!(
            "chain k={k}: activation={:.1}ms disposal={:.1}ms factories={} drops={}",
            outcome.1.as_secs_f64() * 1e3,
            outcome.2.as_secs_f64() * 1e3,
            outcome.4,
            outcome.3.len()
        );
        assert_eq!(outcome.0, 1);
        assert_eq!(outcome.4, k);
        let expected: Vec<usize> = (0..k).collect();
        assert_eq!(outcome.3, expected, "chain disposes from the top down");
    }

    // 4. Failure modes at scale: missing dependency, self-requirement, duplicate, cycle.
    // 15 registered roots + the one missing requirement stays within the 16-requirement limit.
    let missing = Graph::flat_root(1000, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14])
        .with_missing_root();
    let started = Instant::now();
    let error = build_graph(&missing, Fail::None, false)
        .err()
        .expect("missing dependency must fail");
    assert!(error.contains("scale.missing.v1"));
    println!(
        "build failure (missing dependency, 1000 plugins) in {:.1}ms: {error}",
        started.elapsed().as_secs_f64() * 1e3
    );
    let mut self_req = Graph::flat(1000);
    self_req.deps[999] = vec![999];
    let error = build_graph(&self_req, Fail::None, false)
        .err()
        .expect("self-requirement must fail");
    assert!(error.contains("requires its own capability"));

    let mut cyclic = Graph::chain(500);
    cyclic.deps[499] = vec![0];
    let started = Instant::now();
    let error = build_graph(&cyclic, Fail::None, false)
        .err()
        .expect("cycle must fail");
    println!(
        "build failure (500-node cycle) in {:.1}ms, message_len={}: starts with cycle path={}",
        started.elapsed().as_secs_f64() * 1e3,
        error.len(),
        error.starts_with("dependency cycle:")
    );
    assert!(error.starts_with("dependency cycle:"));

    let mut builder = RegistryBuilder::new();
    let duplicate_cap = cap(0);
    let duplicate_key = ServiceKey::<SynthService>::new(duplicate_cap);
    let factory = |_deps: &ServiceAccess<'_>| {
        Ok(SynthService {
            id: 0,
            _deps: Vec::new(),
            drops: None,
        })
    };
    builder
        .register_service::<SynthService>(
            service_desc(leak("dup.one".into()), duplicate_cap, Vec::new()),
            &duplicate_key,
            factory,
        )
        .unwrap();
    let error = builder
        .register_service::<SynthService>(
            service_desc(leak("dup.two".into()), duplicate_cap, Vec::new()),
            &duplicate_key,
            factory,
        )
        .unwrap_err();
    println!("duplicate capability refused: {error}");

    // 5. Activation failure inside a wide graph, isolation and explicit recovery.
    let failing_leaf = Graph::wide(10, 3).n - 1;
    let failed = build_graph(&Graph::wide(10, 3), Fail::At(failing_leaf), true).unwrap();
    let error = activate(&failed).unwrap_err();
    println!("wide activation with failing leaf: {error:?}");
    assert!(matches!(error, KernelError::Unavailable { .. }));
    let started = Instant::now();
    assert!(
        failed
            .registry
            .retry(&format!("scale.plugin.{failing_leaf}"))
    );
    assert_eq!(activate(&failed).unwrap(), 1);
    println!(
        "recovery after retrying one failing leaf: {:.1}ms",
        started.elapsed().as_secs_f64() * 1e3
    );
    failed.registry.shutdown();

    // 6. Concurrent reads on the wide graph: one shared activation, then parallel invocations.
    let concurrent = build_graph(&Graph::wide(10, 3), Fail::None, false).unwrap();
    let concurrent = Arc::new(concurrent);
    let threads = 8usize;
    let per_thread = 200usize;
    let barrier = Arc::new(Barrier::new(threads + 1));
    let mut workers = Vec::new();
    for _ in 0..threads {
        let built = Arc::clone(&concurrent);
        let barrier = Arc::clone(&barrier);
        workers.push(thread::spawn(move || {
            let mut samples = Vec::with_capacity(per_thread);
            barrier.wait();
            for _ in 0..per_thread {
                let started = Instant::now();
                assert_eq!(activate(&built).unwrap(), 1);
                samples.push(started.elapsed());
            }
            samples
        }));
    }
    barrier.wait();
    let started = Instant::now();
    let mut all = Vec::new();
    for worker in workers {
        all.extend(worker.join().unwrap());
    }
    let elapsed = started.elapsed();
    summarize("concurrent invoke wide 1110 (8 threads x 200)", &mut all);
    println!(
        "concurrent throughput: {:.0} reads/s total; factories_started={} (one shared activation)",
        (threads * per_thread) as f64 / elapsed.as_secs_f64(),
        concurrent.factories.load(Ordering::SeqCst)
    );
    assert_eq!(concurrent.factories.load(Ordering::SeqCst), 1110);
    concurrent.registry.shutdown();

    // 7. Repeated registration + disposal cycles and RSS stability.
    let graph = Graph::flat_root(50, &[0, 1, 2, 3, 4, 5, 6, 7]);
    print_rss("rss before 100 register/invoke/dispose cycles");
    let started = Instant::now();
    for _ in 0..100 {
        let built = build_graph(&graph, Fail::None, false).unwrap();
        assert_eq!(activate(&built).unwrap(), 1);
        built.registry.shutdown();
    }
    println!(
        "100 register/invoke/dispose cycles (50 services + query): total={:.1}ms",
        started.elapsed().as_secs_f64() * 1e3
    );
    print_rss("rss after 100 register/invoke/dispose cycles");

    // 8. Concurrent cancellation while an activation dependency is blocked.
    static ENTERED: Barrier = Barrier::new(2);
    static RELEASE: Barrier = Barrier::new(2);
    let mut cancelling = RegistryBuilder::new();
    cancelling
        .register_service::<SynthService>(
            service_desc(
                leak("slow.svc".into()),
                leak("slow.svc.v1".into()),
                Vec::new(),
            ),
            &ServiceKey::<SynthService>::new(leak("slow.svc.v1".into())),
            |_deps| {
                ENTERED.wait();
                RELEASE.wait();
                Ok(SynthService {
                    id: 0,
                    _deps: Vec::new(),
                    drops: None,
                })
            },
        )
        .unwrap();
    cancelling
        .register_query::<ScaleQuery>(
            service_desc(
                leak("slow.root".into()),
                "scale.root.v1",
                vec![leak("slow.svc.v1".into())],
            ),
            |_deps| Ok(Box::new(ScaleHandler) as Box<dyn QueryHandler<ScaleQuery>>),
        )
        .unwrap();
    let cancelling = Arc::new(cancelling.build().unwrap());
    let (result_tx, result_rx) = std::sync::mpsc::channel();
    let mut waiters = Vec::new();
    for _ in 0..4 {
        let registry = Arc::clone(&cancelling);
        let tx = result_tx.clone();
        waiters.push(thread::spawn(move || {
            let _ = tx.send(activate_registry(&registry, &scope()));
        }));
    }
    ENTERED.wait();
    let deadline = Instant::now() + Duration::from_secs(10);
    // Callers wait on the query plugin while its dependency factory is blocked.
    while cancelling.waiters_for_test("slow.root") == 0 && Instant::now() < deadline {
        thread::yield_now();
    }
    let r = Arc::clone(&cancelling);
    let sd = thread::spawn(move || r.shutdown());
    while !cancelling.is_closing() {
        thread::yield_now();
    }
    RELEASE.wait();
    sd.join().unwrap();
    let mut outcomes = Vec::new();
    for _ in 0..4 {
        outcomes.push(
            result_rx
                .recv_timeout(Duration::from_secs(10))
                .expect("waiter must wake after shutdown"),
        );
    }
    for waiter in waiters {
        waiter.join().unwrap();
    }
    println!("concurrent cancellation: {outcomes:?}");
    assert!(outcomes.iter().all(|outcome| matches!(
        outcome,
        Err(KernelError::Unavailable { .. }) | Err(KernelError::Cancelled { .. })
    )));
}

fn activate_registry(
    registry: &Registry,
    scope: &RequestScope<'_>,
) -> std::result::Result<usize, KernelError> {
    registry.invoke::<ScaleQuery>(*scope, ())
}
