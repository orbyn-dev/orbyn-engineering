//! Builds the compiled Kernel registry for Core startup (pilot).
//!
//! Only first-party plugins compiled into this binary are registered. When the registry itself
//! cannot be built (a defect in compiled registrations), the failure is logged and the empty
//! registry is used: every registered read degrades to its original implementation and no user
//! workflow breaks.
use crate::app::Core;
use crate::plugins::kernel::{Registry, RegistryBuilder};

pub(super) fn build() -> Registry {
    build_with(|builder| {
        crate::crew::briefing::kernel::register_kernel(builder)?;
        crate::conversation::plan_kernel::register_kernel(builder)
    })
}

/// Registers the compiled pilot plugins through `register` and builds the registry. A defect in
/// compiled registrations is logged and yields an empty registry, never a startup failure.
fn build_with(register: impl FnOnce(&mut RegistryBuilder) -> Result<(), String>) -> Registry {
    let mut builder = RegistryBuilder::new();
    if let Err(error) = register(&mut builder) {
        tracing::error!(
            %error,
            "could not register the Kernel pilot plugins; original read paths remain"
        );
        return Registry::empty();
    }
    match builder.build() {
        Ok(registry) => registry,
        Err(error) => {
            tracing::error!(
                %error,
                "could not build the Kernel registry; original read paths remain"
            );
            Registry::empty()
        }
    }
}

impl Core {
    /// Whether the trusted local pilot selection routes `query_key` through the registered
    /// implementation. `*` selects every registered pilot read; an empty list keeps the originals.
    pub(crate) fn kernel_read_selected(&self, query_key: &str) -> bool {
        self.config
            .kernel_reads
            .iter()
            .any(|entry| entry == "*" || entry == query_key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conversation::plan_kernel::PlanQuery;
    use crate::crew::briefing::kernel::BriefingQuery;
    use crate::plugins::kernel::AvailabilityState;

    #[test]
    fn the_shipped_registration_builds_both_pilot_reads_eligible() {
        let registry = build();
        assert_eq!(registry.plugins().len(), 3);
        assert_eq!(
            registry.read_availability::<BriefingQuery>().state,
            AvailabilityState::Eligible
        );
        assert_eq!(
            registry.read_availability::<PlanQuery>().state,
            AvailabilityState::Eligible
        );
    }

    #[test]
    fn a_failed_registration_yields_an_empty_registry_instead_of_a_startup_error() {
        let registry = build_with(|_builder| Err("injected registration failure".into()));
        assert!(registry.plugins().is_empty());
        assert_eq!(
            registry.read_availability::<BriefingQuery>().state,
            AvailabilityState::Unavailable
        );
        assert_eq!(
            registry.read_availability::<PlanQuery>().state,
            AvailabilityState::Unavailable
        );
    }

    /// Manual performance comparison: set `ORBYN_KERNEL_PERF=1` and run this test with
    /// `--nocapture`. Compares the original and registered paths on the same Core, data and fixture
    /// with selection as the only variable, balanced alternating order (random start) and 30 cold launches + 150 warm
    /// transitions per candidate. A normal test run returns immediately without measuring.
    #[test]
    fn performance_comparison_between_original_and_registered_reads() {
        if !matches!(
            std::env::var("ORBYN_KERNEL_PERF").as_deref(),
            Ok("1" | "true" | "yes")
        ) {
            return;
        }
        use std::hint::black_box;
        use std::time::{Duration, Instant};

        use orbyn_contracts::{
            AlwaysOnObservationKind, RecordObservationRequest, SessionPlan, SessionPlanStep,
            UpdateSessionPlan,
        };

        use crate::app::CoreConfig;
        use crate::crew::fixtures;

        fn next_random(seed: &mut u64) -> u64 {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            *seed
        }

        fn summarize(label: &str, samples: &mut [Duration]) -> (f64, f64) {
            samples.sort();
            let count = samples.len();
            let median = if count.is_multiple_of(2) {
                (samples[count / 2 - 1] + samples[count / 2]) / 2
            } else {
                samples[count / 2]
            };
            let p95 = samples[((count * 95).div_ceil(100))
                .saturating_sub(1)
                .min(count - 1)];
            let p50 = median.as_secs_f64() * 1e6;
            let p95 = p95.as_secs_f64() * 1e6;
            println!("{label}: n={count} p50={p50:.1}us p95={p95:.1}us");
            (p50, p95)
        }

        fn pct_delta(registered: f64, original: f64) -> f64 {
            if original == 0.0 {
                0.0
            } else {
                (registered - original) / original * 100.0
            }
        }

        fn time_briefing(core: &mut Core, project_id: &str, registered: bool) -> Duration {
            if registered {
                core.config.kernel_reads = vec!["*".into()];
            } else {
                core.config.kernel_reads.clear();
            }
            let started = Instant::now();
            let briefing = core.crew_return_briefing(project_id).unwrap();
            black_box(briefing);
            started.elapsed()
        }

        fn time_plan(core: &mut Core, thread_id: &str, registered: bool) -> Duration {
            if registered {
                core.config.kernel_reads = vec!["*".into()];
            } else {
                core.config.kernel_reads.clear();
            }
            let started = Instant::now();
            let plan = core.session_plan(thread_id).unwrap();
            black_box(plan);
            started.elapsed()
        }

        // Registry construction cost (first-party compiled plugins only, no factory runs).
        let mut build_samples = Vec::new();
        for _ in 0..100 {
            let started = Instant::now();
            let registry = super::build();
            build_samples.push(started.elapsed());
            black_box(&registry);
        }
        let _ = summarize("kernel registry build", &mut build_samples);

        let dir = crate::testing::TempDir::new();
        let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        config.kernel_reads = Vec::new();
        let project_id;
        let first_thread;
        let second_thread;
        {
            let core = Core::open(config.clone()).unwrap();
            let path = dir.path().join("perf-project");
            let project = fixtures::project(&core, &path.to_string_lossy(), "PerfKernel", false);
            core.store.trust_project(&project.id, "test").unwrap();
            core.record_always_on_observation(
                &project.id,
                RecordObservationRequest {
                    kind: AlwaysOnObservationKind::CiFailure,
                    source_key: "github:ci".into(),
                    revision: "rev-2".into(),
                    dedup_key: "ci:main:unit".into(),
                    summary: "Unit suite failed".into(),
                    owned_paths: vec![],
                    evidence_uri: None,
                    status: None,
                },
                None,
            )
            .unwrap();
            let thread = |title: &str| {
                fixtures::thread(
                    &core,
                    fixtures::ThreadSeed::new(&project.id, title, "codex", &path.to_string_lossy()),
                )
                .id
            };
            first_thread = thread("Chief A");
            second_thread = thread("Chief B");
            for (thread_id, title) in [(&first_thread, "Plan A"), (&second_thread, "Plan B")] {
                core.update_session_plan(
                    thread_id,
                    &UpdateSessionPlan {
                        expected_revision: 0,
                        plan: Some(SessionPlan {
                            id: String::new(),
                            title: title.into(),
                            markdown: "Local plan body".into(),
                            constraints: String::new(),
                            steps: vec![SessionPlanStep {
                                id: "s1".into(),
                                title: "Step".into(),
                                completed: false,
                                ..Default::default()
                            }],
                        }),
                    },
                )
                .unwrap();
            }
            project_id = project.id;
        }

        // 30 cold launches per candidate in balanced alternating order with a random start, same data/dir.
        let mut cold_original = Vec::new();
        let mut cold_registered = Vec::new();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let invert = next_random(&mut seed) & 1 == 1;
        for index in 0..30 {
            let original_first = (index % 2 == 0) ^ invert;
            for registered in [original_first, !original_first] {
                let mut candidate = config.clone();
                if registered {
                    candidate.kernel_reads = vec!["*".into()];
                }
                let started = Instant::now();
                let core = Core::open(candidate).unwrap();
                let elapsed = started.elapsed();
                drop(core);
                if registered {
                    cold_registered.push(elapsed);
                } else {
                    cold_original.push(elapsed);
                }
            }
        }
        let (cold_original_p50, cold_original_p95) =
            summarize("cold Core::open original", &mut cold_original);
        let (cold_registered_p50, cold_registered_p95) =
            summarize("cold Core::open registered", &mut cold_registered);

        // 150 warm briefing reads and 150 warm plan reads (thread switching) per candidate in balanced
        // alternating order with a random start, on the same Core and data. The first registered warm
        // call includes lazy plugin activation; the remaining 149 measure the warm registered path.
        let mut core = Core::open(config).unwrap();
        let mut briefing_original = Vec::new();
        let mut briefing_registered = Vec::new();
        let mut plan_original = Vec::new();
        let mut plan_registered = Vec::new();
        let invert = next_random(&mut seed) & 1 == 1;
        for index in 0..150 {
            let original_first = (index % 2 == 0) ^ invert;
            for registered in [original_first, !original_first] {
                let sample = time_briefing(&mut core, &project_id, registered);
                if registered {
                    briefing_registered.push(sample);
                } else {
                    briefing_original.push(sample);
                }
            }
            let thread = if index % 2 == 0 {
                &first_thread
            } else {
                &second_thread
            };
            for registered in [original_first, !original_first] {
                let sample = time_plan(&mut core, thread, registered);
                if registered {
                    plan_registered.push(sample);
                } else {
                    plan_original.push(sample);
                }
            }
        }
        let (brief_original_p50, brief_original_p95) =
            summarize("warm briefing original", &mut briefing_original);
        let (brief_registered_p50, brief_registered_p95) =
            summarize("warm briefing registered", &mut briefing_registered);
        let (plan_original_p50, plan_original_p95) =
            summarize("warm plan original", &mut plan_original);
        let (plan_registered_p50, plan_registered_p95) =
            summarize("warm plan registered", &mut plan_registered);
        println!(
            "profile: debug test build on a shared Linux box (`cargo test -p orbyn-core --lib`, no release profile); the first registered warm call includes lazy activation; cold open builds the same registry in both arms (A/A for selection), so its delta measures noise while the standalone registry build above is the startup cost; order is balanced (half each arm first)."
        );
        println!(
            "p95 delta (registered vs original): cold open {:+.1}% ; briefing {:+.1}% ; plan {:+.1}% ; p50 delta: cold open {:+.1}% ; briefing {:+.1}% ; plan {:+.1}%",
            pct_delta(cold_registered_p95, cold_original_p95),
            pct_delta(brief_registered_p95, brief_original_p95),
            pct_delta(plan_registered_p95, plan_original_p95),
            pct_delta(cold_registered_p50, cold_original_p50),
            pct_delta(brief_registered_p50, brief_original_p50),
            pct_delta(plan_registered_p50, plan_original_p50),
        );

        // One observation per registered call (ring capped at 64); the legacy calls record none.
        assert_eq!(core.kernel.observations().len(), 64);
        assert!(core.crew_return_briefing(&project_id).is_ok());
        assert!(core.session_plan(&first_thread).is_ok());
        assert_eq!(core.kernel.observations().len(), 64);
    }
}
