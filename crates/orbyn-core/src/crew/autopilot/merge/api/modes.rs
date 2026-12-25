use orbyn_contracts as wire;

use super::{MODES_MAX, cap, mode_core, mode_wire};
use crate::app::Core;
use crate::crew::autopilot::{Mode, ModeScope};
use crate::crew::valid_id;
use crate::error::{CoreError, Result};

impl Core {
    /// With the Crew Preview flag off, nothing here exists.
    pub(in crate::crew) fn crew_preview_only(&self) -> Result<()> {
        if self.config.crew_preview {
            Ok(())
        } else {
            Err(CoreError::NotFound("route".into()))
        }
    }

    /// The Preview flag as a route reads it: on, or not found.
    pub fn crew_preview_state(&self) -> Result<wire::CrewPreviewState> {
        self.crew_preview_only()?;
        Ok(wire::CrewPreviewState { enabled: true })
    }

    pub(super) fn saved_default(&self) -> Result<Option<Mode>> {
        Ok(self
            .store
            .crew_autopilot_mode_of("default")?
            .and_then(|text| Mode::parse(&text)))
    }

    /// The modes the person has saved.
    pub fn autopilot_modes(&self) -> Result<wire::AutopilotModes> {
        self.crew_preview_only()?;
        let (rows, truncated) = cap(
            self.store.crew_autopilot_modes_all(MODES_MAX + 1)?,
            MODES_MAX as usize,
        );
        let entries = rows
            .into_iter()
            .filter_map(|(scope, mode, updated_at)| {
                let mode = mode_wire(Mode::parse(&mode)?);
                // A background crew's mode is always off (the code's rule), so a stored row for it is not a setting to show.
                if scope
                    .strip_prefix("crew:")
                    .is_some_and(|id| self.crew_background_lead(id))
                {
                    return None;
                }
                let (scope, id) = match scope.split_once(':') {
                    Some(("repo", id)) => (wire::AutopilotScopeKind::Repo, Some(id.to_owned())),
                    Some(("crew", id)) => (wire::AutopilotScopeKind::Crew, Some(id.to_owned())),
                    None if scope == "default" => (wire::AutopilotScopeKind::Default, None),
                    _ => return None,
                };
                Some(wire::AutopilotModeEntry {
                    scope,
                    id,
                    mode,
                    updated_at,
                })
            })
            .collect();
        let saved = self.saved_default()?;
        Ok(wire::AutopilotModes {
            confirmed: saved.is_some(),
            effective_default: mode_wire(saved.unwrap_or_default()),
            entries,
            truncated,
        })
    }

    /// A crew whose Autopilot mode a person may set: it is a crew with a task, and not a background one. Execution profiles apply to a
    /// crew through the same check.
    pub(crate) fn crew_mode_target(&self, id: &str) -> Result<()> {
        self.crew_preview_only()?;
        valid_id(id)?;
        if self.store.crew_tasks_in_crew(id)?.is_empty() {
            return Err(CoreError::NotFound("crew".into()));
        }
        if self.crew_background_lead(id) {
            return Err(CoreError::PolicyDenied(
                "A background crew's merges always wait for a person; its mode cannot be changed."
                    .into(),
            ));
        }
        Ok(())
    }

    /// Saves the person's mode for a scope, through the one setter the core has. A repository must be a project and a crew must
    /// have a task, so a mode cannot be saved for a name that is nothing.
    pub fn autopilot_set_mode(&self, change: &wire::AutopilotModeChange) -> Result<()> {
        self.crew_preview_only()?;
        let scope = match (change.scope, change.id.as_deref()) {
            (wire::AutopilotScopeKind::Default, None) => ModeScope::Default,
            (wire::AutopilotScopeKind::Default, Some(_)) => {
                return Err(CoreError::Invalid("the default mode has no id".into()));
            }
            (wire::AutopilotScopeKind::Repo, Some(id)) => {
                valid_id(id)?;
                self.store.project(id)?;
                ModeScope::Repo(id.to_owned())
            }
            (wire::AutopilotScopeKind::Crew, Some(id)) => {
                self.crew_mode_target(id)?;
                ModeScope::Crew(id.to_owned())
            }
            _ => return Err(CoreError::Invalid("name the repository or crew".into())),
        };
        self.set_crew_autopilot_mode(&scope, mode_core(change.mode))
    }

    /// The person keeps the default as it is: it is saved, so the first-run banner is done. It changes no mode.
    pub fn autopilot_confirm(&self) -> Result<()> {
        self.crew_preview_only()?;
        let mode = self.saved_default()?.unwrap_or_default();
        self.set_crew_autopilot_mode(&ModeScope::Default, mode)
    }
}

#[cfg(test)]
mod tests {
    use super::super::scrub::Scrubs;
    use super::*;
    use crate::app::CoreConfig;
    use crate::testing::TempDir;

    #[test]
    fn saved_default_and_scrubs_of_propagate_store_errors() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.crew_preview = true;
        let core = Core::open(config).unwrap();
        let db_path = core.config.data_dir.join("orbyn.sqlite3");
        rusqlite::Connection::open(&db_path)
            .unwrap()
            .execute_batch("DROP TABLE crew_autopilot_modes; DROP TABLE crew_answer_keys;")
            .unwrap();

        assert!(core.saved_default().is_err());
        assert!(core.autopilot_confirm().is_err());
        assert!(core.held_needles("task-1").is_err());
        let mut scrubs = Scrubs::new(&core).unwrap();
        assert!(scrubs.of("task-1").is_err());
    }
}
