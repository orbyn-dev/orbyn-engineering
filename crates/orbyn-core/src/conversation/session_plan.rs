//! A person can carry an accepted checkpoint to a fresh session without starting a turn.
use crate::Core;
use crate::error::{CoreError, Result};
use orbyn_contracts::{ContinueSessionPlan, EngineTier, SessionPlanContinuation};

impl Core {
    pub fn continue_session_plan(
        &self,
        source: &str,
        request: &ContinueSessionPlan,
    ) -> Result<SessionPlanContinuation> {
        self.workspace.root()?;
        let thread = self.store.thread(source)?;
        if !self.store.project(&thread.project_id)?.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        if self.is_crew_worker_thread(source) {
            return Err(CoreError::Invalid(
                "Continue a plan from a Solo session.".into(),
            ));
        }
        let driver = self.engines.driver(&thread.engine)?;
        self.check_engine_enabled(&thread.engine, &thread.project_id)?;
        if driver.descriptor().tier == EngineTier::Terminal {
            return Err(CoreError::Invalid(
                "Switch to an engine that can receive an attached plan before continuing.".into(),
            ));
        }
        self.store.continue_session_plan(&thread, request)
    }
}
