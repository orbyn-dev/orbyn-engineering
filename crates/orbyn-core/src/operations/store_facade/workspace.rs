//! Project and session-plan store facades on `Core`.

use orbyn_contracts::{
    Project, SessionPlanAssignment, SessionPlanContinuation, SessionPlanState,
    SessionPlanStepResults, SessionPlanStepSearch, SessionPlanSummary, UpdateSessionPlan,
};

use crate::Core;
use crate::error::Result;
use crate::plugins::kernel::{KernelError, RequestScope};

impl Core {
    pub fn project(&self, id: &str) -> Result<Project> {
        self.store.project(id)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>> {
        self.store.list_projects()
    }

    pub fn trust_project(&self, id: &str, actor: &str) -> Result<Project> {
        self.store.trust_project(id, actor)
    }

    pub fn project_session_plans(&self, project: &str) -> Result<Vec<SessionPlanSummary>> {
        self.store.project_session_plans(project)
    }

    pub fn search_plan_steps(
        &self,
        project: &str,
        request: &SessionPlanStepSearch,
    ) -> Result<SessionPlanStepResults> {
        self.store.search_plan_steps(project, request)
    }

    /// Returns the latest session plan for a thread.
    ///
    /// When the trusted local pilot selection names `thread.plan.read.v1`, the read runs through
    /// the registered Kernel query; otherwise, and when that path is unavailable, fails internally
    /// or is cancelled by shutdown, the untouched original store read serves it. A domain refusal
    /// (for example a missing thread's NotFound) surfaces unchanged and is never retried. There is no
    /// project-trust gate here, matching the original read.
    pub fn session_plan(&self, thread: &str) -> Result<SessionPlanState> {
        if !self.kernel_read_selected(crate::conversation::plan_kernel::QUERY_KEY) {
            return self.session_plan_original(thread);
        }
        // The original accepted any id and answered NotFound for unknown ones; scope validation
        // would answer Invalid, so malformed ids keep the original path.
        let Ok(scope) = RequestScope::thread(thread) else {
            return self.session_plan_original(thread);
        };
        let reader = crate::conversation::plan_kernel::PlanReader::for_thread(
            self.store.clone(),
            thread.to_owned(),
        );
        match self
            .kernel
            .invoke::<crate::conversation::plan_kernel::PlanQuery>(&scope, &reader, ())
        {
            Ok(state) => Ok(state),
            Err(KernelError::Refused(error)) => Err(error),
            Err(error) => {
                debug_assert!(error.may_fall_back());
                // Warn once per process so a sticky failure is visible without flooding logs; shutdown
                // cancellations also land here and repeat on every request until the process exits.
                static FALLBACK_WARNED: std::sync::Once = std::sync::Once::new();
                FALLBACK_WARNED.call_once(|| {
                    tracing::warn!(
                        plugin = error.plugin(),
                        "the registered session plan read is unavailable; falling back to the original implementation (later fallbacks are not logged)"
                    );
                });
                self.session_plan_original(thread)
            }
        }
    }

    /// The original session plan read (one latest-revision snapshot), kept as the fallback.
    pub(crate) fn session_plan_original(&self, thread: &str) -> Result<SessionPlanState> {
        self.store.session_plan(thread)
    }

    pub fn session_plan_assignments(&self, source: &str) -> Result<Vec<SessionPlanAssignment>> {
        self.store.session_plan_assignments(source)
    }

    pub fn session_plan_continuations(&self, thread: &str) -> Result<Vec<SessionPlanContinuation>> {
        self.store.session_plan_continuations(thread)
    }

    pub fn session_plan_history(&self, thread: &str) -> Result<Vec<SessionPlanState>> {
        self.store.session_plan_history(thread)
    }

    pub fn update_session_plan(
        &self,
        thread: &str,
        update: &UpdateSessionPlan,
    ) -> Result<SessionPlanState> {
        self.store.update_session_plan(thread, update)
    }
}
