//! Project and session-plan store facades on `Core`.

use orbyn_contracts::{
    Project, SessionPlanAssignment, SessionPlanContinuation, SessionPlanState,
    SessionPlanStepResults, SessionPlanStepSearch, SessionPlanSummary, UpdateSessionPlan,
};

use crate::Core;
use crate::error::Result;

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

    pub fn session_plan(&self, thread: &str) -> Result<SessionPlanState> {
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
