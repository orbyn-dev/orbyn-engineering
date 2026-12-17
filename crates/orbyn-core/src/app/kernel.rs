//! Builds the compiled Kernel registry for Core startup (pilot).
//!
//! Only first-party plugins compiled into this binary are registered. When the registry itself
//! cannot be built (a defect in compiled registrations), the failure is logged and the empty
//! registry is used: every registered read degrades to its original implementation and no user
//! workflow breaks.
use crate::app::Core;
use crate::plugins::kernel::{Registry, RegistryBuilder};

pub(super) fn build() -> Registry {
    build_with(crate::crew::briefing::kernel::register_kernel)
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
    use crate::crew::briefing::kernel::BriefingQuery;
    use crate::plugins::kernel::AvailabilityState;

    #[test]
    fn the_shipped_registration_builds_an_eligible_briefing_read() {
        let registry = build();
        assert_eq!(registry.plugins().len(), 2);
        assert_eq!(
            registry.read_availability::<BriefingQuery>().state,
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
    }
}
