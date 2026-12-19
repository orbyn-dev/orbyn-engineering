//! Builds the compiled Kernel registry for Core startup (pilot).
//!
//! Only first-party plugins compiled into this binary are registered. When the registry itself
//! cannot be built (a defect in compiled registrations), the failure is logged and the empty
//! registry is used: every registered read degrades to its original implementation and no user
//! workflow breaks.
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::app::Core;
use crate::plugins::kernel::{
    IntegrationRegistry, KernelError, KernelIntegrationSelector, ReadQuery, Registry,
    RegistryBuilder,
};

pub(crate) const CONTEXT_ASSEMBLE_KEY: &str = "context.assemble.v1";

pub(super) fn build(kernel_reads: &[String]) -> Registry {
    if kernel_reads.is_empty() {
        // Trusted local rollback: no registered read can be selected, so skip registry construction
        // entirely. The original implementations serve every read and a future registration defect
        // cannot affect a legacy rollback.
        return Registry::empty();
    }
    build_with(|builder| {
        crate::crew::briefing::kernel::register_kernel(builder)?;
        crate::conversation::plan_kernel::register_kernel(builder)?;
        crate::crew::maintenance::kernel::register_kernel(builder)?;
        crate::crew::always_on::kernel::register_kernel(builder)?;
        crate::crew::roster_kernel::register_kernel(builder)?;
        crate::governance::computer::kernel::register_kernel(builder)?;
        crate::source_control::scm::watch_kernel::register_kernel(builder)?;
        crate::source_control::scm::step_watch_kernel::register_kernel(builder)?;
        crate::plugins::voice::kernel::register_kernel(builder)?;
        crate::agents::adapter::kernel_read::register_kernel(builder)?;
        crate::crew::needs_you_kernel::register_kernel(builder)?;
        crate::conversation::automations::kernel::register_kernel(builder)?;
        crate::tools::mcp::kernel::register_kernel(builder)?;
        crate::browser::preview::kernel::register_kernel(builder)?;
        crate::issues::kernel::register_kernel(builder)?;
        crate::crew::flow::kernel::register_kernel(builder)
    })
}

pub(super) fn build_integrations(kernel_integrations: &[String]) -> IntegrationRegistry {
    let mut registry =
        IntegrationRegistry::new(KernelIntegrationSelector::from_keys(kernel_integrations));
    for descriptor in [
        crate::crew::reality::kernel::INTEGRATION,
        crate::crew::counterexamples::kernel::INTEGRATION,
        crate::crew::supervision_kernel::INTEGRATION,
        crate::crew::routing_kernel::INTEGRATION,
        crate::plugins::voice::kernel::INTEGRATION,
        crate::tools::mcp::kernel::APP_TOOL_INFO_INTEGRATION,
        crate::browser::preview::kernel::INTEGRATION,
        crate::governance::computer::kernel::POLICY_EVAL_INTEGRATION,
        crate::issues::kernel::INTEGRATION,
    ] {
        if let Err(error) = registry.register(descriptor) {
            tracing::error!(
                %error,
                key = descriptor.key,
                "could not register Kernel integration adapter; legacy path remains"
            );
            return IntegrationRegistry::new(KernelIntegrationSelector::Legacy);
        }
    }
    registry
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

    /// Whether the trusted local selector routes turn context assembly through ordered
    /// contributors (`context.assemble.v1`). `ORBYN_KERNEL_CONTEXT` overrides the read selection;
    /// otherwise a wildcard or an explicit key enables it.
    pub(crate) fn kernel_context_selected(&self) -> bool {
        match self.config.kernel_context {
            Some(selected) => selected,
            None => self.kernel_read_selected(CONTEXT_ASSEMBLE_KEY),
        }
    }

    /// Whether the compiled Kernel integration adapter `key` is active (registered, selected,
    /// not forced legacy, and not shut down).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn kernel_integration_selected(&self, key: &str) -> bool {
        self.integrations.is_active(key)
    }

    /// Compiled Kernel integration adapter registry.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn integration_registry(&self) -> &IntegrationRegistry {
        &self.integrations
    }

    /// Invokes registered read `Q`; surfaces refusals and falls back to `original` once-logged.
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
                    tracing::warn!(plugin = error.plugin(), query = Q::KEY, "kernel fallback");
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
    use crate::conversation::automations::kernel::{
        AutomationsHistoryQuery, AutomationsTasksQuery,
    };
    use crate::conversation::plan_kernel::PlanQuery;
    use crate::crew::always_on::kernel::AlwaysOnReadQuery;
    use crate::crew::briefing::kernel::BriefingQuery;
    use crate::crew::flow::kernel::{FlowBoardReadQuery, FlowRunReadQuery};
    use crate::crew::maintenance::kernel::MaintenanceQuery;
    use crate::governance::computer::kernel::ComputerStateReadQuery;
    use crate::plugins::kernel::{AvailabilityState, Outcome};
    use crate::source_control::scm::step_watch_kernel::{LinkedPullsQuery, StepWatchQuery};

    fn test_selection() -> Vec<String> {
        vec![
            "crew.briefing.read.v1".to_owned(),
            "thread.plan.read.v1".to_owned(),
        ]
    }

    #[test]
    fn the_shipped_registration_builds_both_pilot_reads_eligible() {
        let registry = build(&test_selection());
        assert_eq!(registry.plugins().len(), 19);
        assert_eq!(
            registry.read_availability::<BriefingQuery>().state,
            AvailabilityState::Eligible
        );
        assert_eq!(
            registry.read_availability::<PlanQuery>().state,
            AvailabilityState::Eligible
        );
        assert_eq!(
            registry.read_availability::<MaintenanceQuery>().state,
            AvailabilityState::Eligible
        );
        assert_eq!(
            registry.read_availability::<AlwaysOnReadQuery>().state,
            AvailabilityState::Eligible
        );
        assert_eq!(
            registry
                .read_availability::<crate::crew::roster_kernel::ThreadBotsReadQuery>()
                .state,
            AvailabilityState::Eligible
        );
        assert_eq!(
            registry.read_availability::<ComputerStateReadQuery>().state,
            AvailabilityState::Eligible
        );
        assert_eq!(
            registry
                .read_availability::<crate::source_control::scm::watch_kernel::PullWatchQuery>()
                .state,
            AvailabilityState::Eligible
        );
        let eligible = AvailabilityState::Eligible;
        let sw = registry.read_availability::<StepWatchQuery>().state;
        let lp = registry.read_availability::<LinkedPullsQuery>().state;
        let vc = registry
            .read_availability::<crate::plugins::voice::kernel::VoiceConfigReadQuery>()
            .state;
        let bp = registry
            .read_availability::<crate::browser::preview::kernel::BrowserPreviewsReadQuery>()
            .state;
        let cap = registry
            .read_availability::<crate::agents::adapter::kernel_read::CapabilityQuery>()
            .state;
        let ny = registry
            .read_availability::<crate::crew::needs_you_kernel::NeedsYouReadQuery>()
            .state;
        let at = registry.read_availability::<AutomationsTasksQuery>().state;
        let ah = registry
            .read_availability::<AutomationsHistoryQuery>()
            .state;
        let mcp = registry
            .read_availability::<crate::tools::mcp::kernel::McpCatalogToolsReadQuery>()
            .state;
        let is = registry
            .read_availability::<crate::issues::kernel::IssuesThreadStateReadQuery>()
            .state;
        let fb = registry.read_availability::<FlowBoardReadQuery>().state;
        let fr = registry.read_availability::<FlowRunReadQuery>().state;
        assert_eq!(
            [sw, lp, vc, bp, cap, ny, at, ah, mcp, is, fb, fr],
            [eligible; 12]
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

    #[test]
    fn verification_integrations_default_off_and_rollback() {
        let (r, c) = (
            crate::crew::reality::kernel::REALITY_COMPARE_KEY,
            crate::crew::counterexamples::kernel::COUNTEREXAMPLE_PROPOSE_KEY,
        );
        let default_reg = build_integrations(&[]);
        assert!(!default_reg.is_active(r) && !default_reg.is_active(c));

        let selected = build_integrations(&[r.to_owned(), c.to_owned()]);
        assert!(selected.is_active(r) && selected.is_active(c));
        selected.force_legacy(r);
        assert!(!selected.is_active(r) && selected.is_active(c));
        selected.shutdown();
        assert!(selected.is_shutdown() && !selected.is_active(c));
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
        assert!(core.engines.driver_registry().is_shutdown());
        assert!(core.engines.provider_registry().is_shutdown());
        assert!(core.integration_registry().is_shutdown());
        assert!(!core.kernel_integration_selected("browser.adapter.v1"));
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

    #[test]
    fn the_default_configuration_routes_both_pilot_reads_through_the_registry() {
        use orbyn_contracts::{
            AlwaysOnObservationKind, RecordObservationRequest, SessionPlan, SessionPlanStep,
            UpdateSessionPlan,
        };

        use crate::crew::fixtures;

        let dir = crate::testing::TempDir::new();
        let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        assert_eq!(
            config.kernel_reads,
            vec![
                "crew.briefing.read.v1".to_owned(),
                "thread.plan.read.v1".to_owned()
            ]
        );
        config.crew_preview = true;
        config.crew_confine_workers = false;
        let mut core = Core::open(config).unwrap();
        let path = dir.path().join("default-project");
        let project = fixtures::project(&core, &path.to_string_lossy(), "DefaultKernel", false);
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
        let thread = fixtures::thread(
            &core,
            fixtures::ThreadSeed::new(&project.id, "Chief", "codex", &path.to_string_lossy()),
        )
        .id;
        core.update_session_plan(
            &thread,
            &UpdateSessionPlan {
                expected_revision: 0,
                plan: Some(SessionPlan {
                    id: String::new(),
                    title: "Default plan".into(),
                    markdown: String::new(),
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

        let briefing = core.crew_return_briefing(&project.id).unwrap();
        let plan = core.session_plan(&thread).unwrap();
        let observations = core.kernel.observations();
        assert_eq!(observations.len(), 2);
        assert_eq!(observations[0].query_key, "crew.briefing.read.v1");
        assert_eq!(observations[0].outcome, Outcome::Ok);
        assert_eq!(observations[1].query_key, "thread.plan.read.v1");
        assert_eq!(observations[1].outcome, Outcome::Ok);
        assert_eq!(briefing.project_id, project.id);
        assert_eq!(plan.plan.as_ref().unwrap().title, "Default plan");

        // Trusted local rollback: clearing the selection restores the original implementations
        // without touching the kernel.
        core.config.kernel_reads.clear();
        let mut registered_briefing = briefing;
        registered_briefing.generated_at.clear();
        let mut rolled_briefing = core.crew_return_briefing(&project.id).unwrap();
        rolled_briefing.generated_at.clear();
        assert_eq!(rolled_briefing, registered_briefing);
        assert_eq!(core.session_plan(&thread).unwrap(), plan);
        assert_eq!(
            core.kernel.observations().len(),
            2,
            "the legacy rollback must not call the kernel"
        );
    }

    #[test]
    fn kernel_context_override_keeps_wildcard_reads_selected() {
        use crate::app::kernel::CONTEXT_ASSEMBLE_KEY;

        let dir = crate::testing::TempDir::new();
        let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        config.crew_confine_workers = false;
        config.kernel_reads = vec!["*".to_owned()];
        config.kernel_context = Some(false);
        let core = Core::open(config.clone()).unwrap();
        assert!(core.kernel_read_selected("crew.briefing.read.v1"));
        assert!(!core.kernel_context_selected());
        drop(core);
        let mut context_on = config.clone();
        context_on.kernel_context = Some(true);
        let core = Core::open(context_on).unwrap();
        assert!(core.kernel_context_selected());
        drop(core);
        let mut reads_explicit = config.clone();
        reads_explicit.kernel_reads = vec![CONTEXT_ASSEMBLE_KEY.to_owned()];
        reads_explicit.kernel_context = None;
        let core = Core::open(reads_explicit).unwrap();
        assert!(core.kernel_context_selected());
        drop(core);
        let mut reads_off = config;
        reads_off.kernel_reads.clear();
        reads_off.kernel_context = None;
        let core = Core::open(reads_off).unwrap();
        assert!(!core.kernel_context_selected());
    }
}
