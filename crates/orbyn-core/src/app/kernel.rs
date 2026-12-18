//! Builds the compiled Kernel registry for Core startup (pilot).
//!
//! Only first-party plugins compiled into this binary are registered. When the registry itself
//! cannot be built (a defect in compiled registrations), the failure is logged and the empty
//! registry is used: every registered read degrades to its original implementation and no user
//! workflow breaks.
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::app::Core;
use crate::plugins::kernel::{KernelError, ReadQuery, Registry, RegistryBuilder};

pub(super) fn build(kernel_reads: &[String]) -> Registry {
    if kernel_reads.is_empty() {
        // Trusted local rollback: no registered read can be selected, so skip registry construction
        // entirely. The original implementations serve every read and a future registration defect
        // cannot affect a legacy rollback.
        return Registry::empty();
    }
    build_with(|builder| {
        crate::crew::briefing::kernel::register_kernel(builder)?;
        crate::conversation::plan_kernel::register_kernel(builder)
    })
}

/// Registers the compiled pilot plugins through `register` and builds the registry. A defect in
/// compiled registrations is logged and yields an empty registry, never a startup failure.
fn build_with(register: impl FnOnce(&mut RegistryBuilder) -> Result<(), String>) -> Registry {
    let mut builder = RegistryBuilder::new();
    let registered = match catch_unwind(AssertUnwindSafe(|| register(&mut builder))) {
        Ok(result) => result,
        Err(_panic) => {
            tracing::error!(
                "Kernel plugin registration panicked; original read paths remain (panic containment is unwind-only)"
            );
            return Registry::empty();
        }
    };
    if let Err(error) = registered {
        tracing::error!(
            %error,
            "could not register the Kernel pilot plugins; original read paths remain"
        );
        return Registry::empty();
    }
    let built = match catch_unwind(AssertUnwindSafe(|| builder.build())) {
        Ok(result) => result,
        Err(_panic) => {
            tracing::error!(
                "Kernel registry build panicked; original read paths remain (panic containment is unwind-only)"
            );
            return Registry::empty();
        }
    };
    match built {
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

    /// Invokes registered read `Q`, surfacing refusals unchanged and falling back to `original`
    /// (logging once via `warned`) on any other [`KernelError`]. Callers check
    /// `kernel_read_selected` first.
    pub(crate) fn invoke_or_original<'a, Q: ReadQuery>(
        &'a self,
        reader: Q::Reader<'a>,
        input: Q::Input,
        warned: &'static std::sync::Once,
        original: impl FnOnce() -> crate::error::Result<Q::Output>,
    ) -> crate::error::Result<Q::Output> {
        match self.kernel.invoke::<Q>(reader, input) {
            Ok(value) => Ok(value),
            Err(KernelError::Refused(error)) => Err(error),
            Err(error) => {
                debug_assert!(error.may_fall_back());
                warned.call_once(|| {
                    tracing::warn!(
                        plugin = error.plugin(),
                        query = Q::KEY,
                        "kernel read fallback"
                    );
                });
                original()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::CoreConfig;
    use crate::conversation::plan_kernel::PlanQuery;
    use crate::crew::briefing::kernel::BriefingQuery;
    use crate::plugins::kernel::AvailabilityState;

    fn test_selection() -> Vec<String> {
        vec![
            "crew.briefing.read.v1".to_owned(),
            "thread.plan.read.v1".to_owned(),
        ]
    }

    #[test]
    fn the_shipped_registration_builds_both_pilot_reads_eligible() {
        let registry = build(&test_selection());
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

    #[test]
    fn a_partial_registration_or_build_failure_yields_an_empty_registry() {
        // First registration succeeds, second fails: the partial builder is dropped and no partial
        // registry is installed.
        let partial = build_with(|builder| {
            crate::crew::briefing::kernel::register_kernel(builder)?;
            Err("injected second registration failure".into())
        });
        assert!(partial.plugins().is_empty());
        assert_eq!(
            partial.read_availability::<BriefingQuery>().state,
            AvailabilityState::Unavailable
        );
        // Registration succeeds but the graph has no provider for the disabled/required capability:
        // the build error also degrades to the empty registry.
        let unbuildable = build_with(|builder| {
            crate::crew::briefing::kernel::register_kernel(builder)?;
            builder.disable("missing.plugin");
            Ok(())
        });
        assert!(unbuildable.plugins().is_empty());
        // A panicking registration is contained in unwind builds and degrades the same way.
        let panicked = build_with(|_builder| panic!("injected registration panic"));
        assert!(panicked.plugins().is_empty());
    }

    #[test]
    fn legacy_selection_skips_registry_construction() {
        let registry = build(&[]);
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

    #[tokio::test]
    async fn core_shutdown_stops_the_kernel_registry() {
        let dir = crate::testing::TempDir::new();
        let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        config.crew_confine_workers = false;
        // The Promote slice makes both pilot keys the compiled default; before it, select them here.
        config.kernel_reads = test_selection();
        let core = Core::open(config).unwrap();
        assert_eq!(
            core.kernel.read_availability::<BriefingQuery>().state,
            AvailabilityState::Eligible
        );
        core.shutdown().await;
        assert_eq!(
            core.kernel.read_availability::<BriefingQuery>().state,
            AvailabilityState::Stopped
        );
        assert_eq!(
            core.kernel.read_availability::<PlanQuery>().state,
            AvailabilityState::Stopped
        );
        // A read after shutdown falls back to the original instead of hanging or touching the closed
        // registry: the missing thread's original refusal comes back unchanged.
        assert!(matches!(
            core.session_plan("missing-thread-after-shutdown"),
            Err(crate::CoreError::NotFound(_))
        ));
    }
}
