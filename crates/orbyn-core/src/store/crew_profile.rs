//! Persistence for global Crew settings (`settings` table under `"crew_global_settings"`)
//! and per-project Crew profiles (`project_preferences` table under `"crew_profile"`).
//! Every write records an audit row in the same SQLite transaction (`self.commit`).
//! Malformed stored JSON fails closed with `CoreError::StoredDataDamaged`.

use orbyn_contracts::{CrewGlobalSettings, CrewThreadMode, ProjectCrewProfile};
use rusqlite::{OptionalExtension, params};
use serde_json::json;

use super::{AuditRecord, Store, insert_audit};
use crate::error::{CoreError, Result};

const GLOBAL_SETTINGS_KEY: &str = "crew_global_settings";
const PROJECT_PROFILE_KEY: &str = "crew_profile";
const THREAD_MODE_PREFIX: &str = "crew_thread_mode:";
const CHANNEL_WAKE_STATE_KEY: &str = "crew_channel_wake_state";

fn audit_source_for(actor: &str) -> &'static str {
    if actor.starts_with("system:") {
        "system"
    } else {
        "user"
    }
}

fn parse_global_settings(raw: &str) -> Result<CrewGlobalSettings> {
    serde_json::from_str::<CrewGlobalSettings>(raw).map_err(|err| {
        CoreError::StoredDataDamaged(format!("corrupted crew_global_settings JSON: {err}"))
    })
}

fn parse_project_profile(project_id: &str, raw: &str) -> Result<ProjectCrewProfile> {
    serde_json::from_str::<ProjectCrewProfile>(raw).map_err(|err| {
        CoreError::StoredDataDamaged(format!(
            "corrupted crew_profile JSON for project '{project_id}': {err}"
        ))
    })
}

impl Store {
    /// Reads global Crew settings, returning defaults when absent.
    /// Fails closed with `CoreError::StoredDataDamaged` on malformed JSON.
    pub fn crew_global_settings(&self) -> Result<CrewGlobalSettings> {
        let Some(raw) = self.setting(GLOBAL_SETTINGS_KEY)? else {
            return Ok(CrewGlobalSettings::default());
        };
        parse_global_settings(&raw)
    }

    /// Saves global Crew settings in `settings` with an audit row in the same transaction.
    pub fn save_crew_global_settings(
        &self,
        settings: &CrewGlobalSettings,
        actor: &str,
    ) -> Result<()> {
        let encoded = serde_json::to_string(settings)?;
        let source = audit_source_for(actor);
        self.commit(|tx, _| {
            insert_audit(
                tx,
                &AuditRecord {
                    actor: actor.to_owned(),
                    action: "crew.global_settings.save".to_owned(),
                    target: GLOBAL_SETTINGS_KEY.to_owned(),
                    decision: None,
                    source: source.to_owned(),
                    thread_id: None,
                    run_id: None,
                    detail: json!({
                        "default_thread_mode": settings.default_thread_mode,
                        "auto_setup_new_projects": settings.auto_setup_new_projects,
                        "bot_animations": settings.bot_animations,
                        "max_parallel_bots": settings.max_parallel_bots,
                        "turn_budget": settings.turn_budget,
                        "cleanup_worktrees": settings.cleanup_worktrees,
                        "roster_count": settings.default_roster.len(),
                    }),
                },
            )?;
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![GLOBAL_SETTINGS_KEY, encoded],
            )?;
            Ok(())
        })
    }

    /// Reads a project's Crew profile, returning `None` if never configured.
    /// Fails closed with `CoreError::StoredDataDamaged` on malformed JSON.
    pub fn project_crew_profile(&self, project_id: &str) -> Result<Option<ProjectCrewProfile>> {
        let raw: Option<String> = self
            .reader()
            .query_row(
                "SELECT value FROM project_preferences WHERE project_id = ?1 AND key = ?2",
                params![project_id, PROJECT_PROFILE_KEY],
                |row| row.get(0),
            )
            .optional()?;
        raw.as_deref()
            .map(|text| parse_project_profile(project_id, text))
            .transpose()
    }

    /// Reads the last Crew thread mode persisted for `thread_id`, if any.
    pub fn crew_thread_mode(&self, thread_id: &str) -> Result<Option<CrewThreadMode>> {
        let key = format!("{THREAD_MODE_PREFIX}{thread_id}");
        let Some(raw) = self.setting(&key)? else {
            return Ok(None);
        };
        serde_json::from_str(&raw).map(Some).map_err(|err| {
            CoreError::StoredDataDamaged(format!(
                "corrupted crew thread mode JSON for '{thread_id}': {err}"
            ))
        })
    }

    /// Persists the last Crew thread mode for `thread_id` so an explicit Solo choice
    /// still holds after a restart.
    pub fn set_crew_thread_mode(&self, thread_id: &str, mode: CrewThreadMode) -> Result<()> {
        let key = format!("{THREAD_MODE_PREFIX}{thread_id}");
        self.set_setting(&key, &serde_json::to_string(&mode)?)
    }

    /// Removes a project's saved Crew profile so it falls back to the global defaults.
    /// Returns whether a stored profile existed. The delete is audited in the same transaction.
    pub fn delete_project_crew_profile(&self, project_id: &str, actor: &str) -> Result<bool> {
        let source = audit_source_for(actor);
        self.commit(|tx, _| {
            let removed = tx.execute(
                "DELETE FROM project_preferences WHERE project_id = ?1 AND key = ?2",
                params![project_id, PROJECT_PROFILE_KEY],
            )?;
            if removed > 0 {
                insert_audit(
                    tx,
                    &AuditRecord {
                        actor: actor.to_owned(),
                        action: "crew.project_profile.delete".to_owned(),
                        target: project_id.to_owned(),
                        decision: None,
                        source: source.to_owned(),
                        thread_id: None,
                        run_id: None,
                        detail: json!({ "deleted": removed }),
                    },
                )?;
            }
            Ok(removed > 0)
        })
    }

    /// Saves a project's Crew profile in `project_preferences` with an audit row in the same transaction.
    pub fn save_project_crew_profile(
        &self,
        profile: &ProjectCrewProfile,
        actor: &str,
    ) -> Result<()> {
        let encoded = serde_json::to_string(profile)?;
        let source = audit_source_for(actor);
        self.commit(|tx, _| {
            insert_audit(
                tx,
                &AuditRecord {
                    actor: actor.to_owned(),
                    action: "crew.project_profile.save".to_owned(),
                    target: profile.project_id.clone(),
                    decision: None,
                    source: source.to_owned(),
                    thread_id: None,
                    run_id: None,
                    detail: json!({
                        "state": profile.state,
                        "roster_count": profile.roster.len(),
                        "stale_reasons_count": profile.stale_reasons.len(),
                        "max_parallel_bots": profile.max_parallel_bots,
                        "turn_budget": profile.turn_budget,
                        "max_depth": profile.max_depth,
                    }),
                },
            )?;
            tx.execute(
                "INSERT INTO project_preferences (project_id, key, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT (project_id, key) DO UPDATE SET value = excluded.value",
                params![profile.project_id, PROJECT_PROFILE_KEY, encoded],
            )?;
            Ok(())
        })
    }

    /// Atomically reads, transforms, and persists a project's Crew profile (with an audit row)
    /// inside a single SQLite write transaction so concurrent Region A updates cannot interleave.
    /// The closure returns `Ok((profile, should_write))`.
    pub fn update_project_crew_profile<F>(
        &self,
        project_id: &str,
        actor: &str,
        f: F,
    ) -> Result<ProjectCrewProfile>
    where
        F: FnOnce(ProjectCrewProfile) -> Result<(ProjectCrewProfile, bool)>,
    {
        let source = audit_source_for(actor);
        self.commit(|tx, _| {
            let raw: Option<String> = tx
                .query_row(
                    "SELECT value FROM project_preferences WHERE project_id = ?1 AND key = ?2",
                    params![project_id, PROJECT_PROFILE_KEY],
                    |row| row.get(0),
                )
                .optional()?;
            let current = match raw.as_deref() {
                Some(text) => parse_project_profile(project_id, text)?,
                None => ProjectCrewProfile::unconfigured(project_id),
            };
            let (next, should_write) = f(current)?;
            if should_write {
                let encoded = serde_json::to_string(&next)?;
                insert_audit(
                    tx,
                    &AuditRecord {
                        actor: actor.to_owned(),
                        action: "crew.project_profile.save".to_owned(),
                        target: next.project_id.clone(),
                        decision: None,
                        source: source.to_owned(),
                        thread_id: None,
                        run_id: None,
                        detail: json!({
                            "state": next.state,
                            "roster_count": next.roster.len(),
                            "stale_reasons_count": next.stale_reasons.len(),
                            "max_parallel_bots": next.max_parallel_bots,
                            "turn_budget": next.turn_budget,
                            "max_depth": next.max_depth,
                        }),
                    },
                )?;
                tx.execute(
                    "INSERT INTO project_preferences (project_id, key, value) VALUES (?1, ?2, ?3)
                     ON CONFLICT (project_id, key) DO UPDATE SET value = excluded.value",
                    params![next.project_id, PROJECT_PROFILE_KEY, encoded],
                )?;
            }
            Ok(next)
        })
    }

    /// Reads the persisted Chief-of-Staff channel wake coordinator JSON snapshot, if any.
    pub fn crew_channel_wake_state(&self) -> Result<Option<String>> {
        self.setting(CHANNEL_WAKE_STATE_KEY)
    }

    /// Persists or clears (`None`) the Chief-of-Staff channel wake coordinator JSON snapshot.
    pub fn save_crew_channel_wake_state(&self, encoded: Option<&str>) -> Result<()> {
        match encoded {
            Some(value) => self.set_setting(CHANNEL_WAKE_STATE_KEY, value),
            None => self.commit(|tx, _| {
                tx.execute(
                    "DELETE FROM settings WHERE key = ?1",
                    [CHANNEL_WAKE_STATE_KEY],
                )?;
                Ok(())
            }),
        }
    }
}
