//! Session-loss/reset handoff: keep the existing handoff path and record the closed checkpoint.

use super::*;

use crate::agents::context_recovery::{CompactionRoute, record_handoff_saved, route_for};

impl RunManager {
    pub(crate) fn reset_session_with_handoff(
        &self,
        thread: &Thread,
        run: &str,
        event_name: &str,
        payload: Value,
    ) -> Result<String> {
        let handoff = self.store.recovery_handoff(&thread.id)?;
        self.store.set_run_handoff(run, &handoff)?;
        self.store
            .note_thread_event(&thread.id, event_name, payload)?;
        let route = match self.engines.driver(&thread.engine) {
            Ok(driver) => route_for(&self.store, &thread.engine, driver.as_ref()),
            Err(_) => CompactionRoute::unsupported(),
        };
        if let Err(error) =
            record_handoff_saved(&self.store, thread, Some(run), &route, &handoff, None)
        {
            tracing::warn!(%error, thread = %thread.id, "could not record the session handoff");
        }
        Ok(handoff)
    }

    pub(crate) fn recover_session(&self, thread: &Thread, run: &str) -> Result<()> {
        self.reset_session_with_handoff(thread, run, "engine.session_lost", json!({}))?;
        Ok(())
    }
}
