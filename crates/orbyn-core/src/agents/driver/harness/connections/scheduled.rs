use super::{EffectiveScope, HarnessConnectionError, HarnessConnectionsManager};

impl super::PersistedConnectionsState {
    pub(super) fn remove_profile_selections(&mut self, trimmed: &str) {
        self.selections.retain(|key, sel| {
            if sel.profile_id != trimmed {
                return true;
            }
            if !key.starts_with("schedule:") {
                return false;
            }
            // Keep an explicit stop for unattended jobs. Empty profile IDs cannot
            // be registered, even if the deleted ID is reused. Clearing the scope
            // explicitly removes this row and restores ordinary inheritance.
            sel.profile_id.clear();
            sel.model_override = None;
            true
        });
    }
}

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
        // Routing splits the qualified ID at the first colon. A local profile
        // can contain one, but only the model suffix can round-trip safely.
        if selected.profile_id.is_empty() || selected.profile_id.contains(':') {
            return Err(HarnessConnectionError::InvalidScope(
                "Choose a new Harness connection for the scheduled task.".into(),
            ));
        }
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

    #[test]
    fn deleted_scheduled_destination_stays_blocked_until_explicit_reset() {
        let dir = TempDir::new();
        let mgr = open_mgr(&dir);
        let project = EffectiveScope::Project {
            project_id: "p".into(),
        };
        let task = EffectiveScope::ScheduledTask {
            project_id: "p".into(),
            schedule_id: "daily".into(),
        };
        for (id, scope) in [
            ("default", EffectiveScope::Global),
            ("project", project.clone()),
            ("deleted", task.clone()),
        ] {
            mgr.upsert_profile(local_spec(id, id, "http://127.0.0.1:11434"))
                .unwrap();
            mgr.set_scope_selection(scope, Some(id.into()), None)
                .unwrap();
        }
        mgr.delete_profile("deleted").unwrap();
        drop(mgr);
        let mgr = open_mgr(&dir);
        mgr.upsert_profile(local_spec(
            "deleted",
            "Replacement",
            "http://127.0.0.1:11435",
        ))
        .unwrap();
        assert!(mgr.scheduled_model("p", "daily").is_err());
        assert_eq!(mgr.resolve_effective_selection(&task).unwrap(), None);
        assert_eq!(
            mgr.set_scope_selection(task.clone(), None, None)
                .unwrap()
                .unwrap()
                .source_scope,
            project
        );
        assert_eq!(mgr.scheduled_model("p", "daily").unwrap(), None);
        mgr.delete_profile("project").unwrap();
        assert_eq!(
            mgr.resolve_effective_selection(&task)
                .unwrap()
                .unwrap()
                .source_scope,
            EffectiveScope::Global
        );
        mgr.set_scope_selection(task, Some("deleted".into()), None)
            .unwrap();
        assert_eq!(
            mgr.scheduled_model("p", "daily").unwrap().as_deref(),
            Some("deleted:local-manual-model")
        );
    }

    #[test]
    fn schedule_rejects_ambiguous_profile_prefix_but_keeps_colons_in_the_model() {
        let dir = TempDir::new();
        let mgr = open_mgr(&dir);
        let scope = EffectiveScope::ScheduledTask {
            project_id: "p".into(),
            schedule_id: "nightly".into(),
        };
        for (id, model) in [("lab", "qwen:8b"), ("lab:qwen", "8b")] {
            let mut spec = local_spec(id, id, "http://127.0.0.1:11434");
            spec.model_id = model.into();
            mgr.upsert_profile(spec).unwrap();
            mgr.set_scope_selection(scope.clone(), Some(id.into()), None)
                .unwrap();
            let result = mgr.scheduled_model("p", "nightly");
            if id == "lab" {
                assert_eq!(result.unwrap().as_deref(), Some("lab:qwen:8b"));
            } else {
                assert!(matches!(
                    result,
                    Err(HarnessConnectionError::InvalidScope(_))
                ));
            }
        }
    }
}
