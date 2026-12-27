use super::{EffectiveScope, HarnessConnectionError, HarnessConnectionsManager};

impl HarnessConnectionsManager {
    /// Resolve only the task override. Without one, ordinary thread creation
    /// still owns project, account and remembered defaults. A broken override
    /// must never silently send a scheduled prompt to a different destination.
    pub(crate) fn scheduled_model(
        &self,
        project_id: &str,
        schedule_id: &str,
    ) -> Result<Option<String>, HarnessConnectionError> {
        let scope = EffectiveScope::ScheduledTask {
            project_id: project_id.into(),
            schedule_id: schedule_id.into(),
        }
        .normalized()?;
        let mut state = self.load_state()?;
        let Some(selected) = state.selections.get(&scope.storage_key()) else {
            return Ok(None);
        };
        let profile = state
            .profiles
            .get_mut(&selected.profile_id)
            .ok_or_else(|| HarnessConnectionError::NotFound(selected.profile_id.clone()))?;
        self.refresh_has_credential(profile);
        if !profile.is_usable() {
            return Err(HarnessConnectionError::InvalidCredential(
                "Reconnect the scheduled task’s Harness profile.".into(),
            ));
        }
        let model = selected
            .model_override
            .as_deref()
            .unwrap_or(&profile.model_id);
        if !profile.allows_model(model) {
            return Err(HarnessConnectionError::InvalidModelId(
                "Choose an enabled model for the scheduled task.".into(),
            ));
        }
        Ok(Some(format!("{}:{model}", profile.profile_id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::driver::harness::connections::tests::{local_spec, open_mgr};
    use crate::testing::TempDir;

    #[test]
    fn missing_schedule_keeps_thread_defaults_but_invalid_scope_or_binding_fails_closed() {
        let dir = TempDir::new();
        let mgr = open_mgr(&dir);
        mgr.upsert_profile(local_spec("local", "Local", "http://127.0.0.1:11434"))
            .unwrap();
        mgr.set_scope_selection(EffectiveScope::Global, Some("local".into()), None)
            .unwrap();
        assert_eq!(mgr.scheduled_model("p", "daily").unwrap(), None);
        assert!(mgr.scheduled_model("p", "bad:id").is_err());
        let scope = EffectiveScope::ScheduledTask {
            project_id: "p".into(),
            schedule_id: "daily".into(),
        };
        mgr.set_scope_selection(scope, Some("local".into()), None)
            .unwrap();
        assert_eq!(
            mgr.scheduled_model("p", "daily").unwrap().as_deref(),
            Some("local:local-manual-model")
        );
        assert_eq!(mgr.scheduled_model("other", "daily").unwrap(), None);
        mgr.revoke_profile_credential("local").unwrap();
        assert!(mgr.scheduled_model("p", "daily").is_err());
    }
}
