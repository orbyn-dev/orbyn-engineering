//! Persistence for global Crew settings (`settings` table under `"crew_global_settings"`)
//! and per-project Crew profiles (`project_preferences` table under `"crew_profile"`).
//! Every write records an audit row in the same SQLite transaction (`self.commit`).
//! Malformed stored JSON fails closed with `CoreError::StoredDataDamaged`.

use std::collections::HashSet;

use orbyn_contracts::{BotQueueItem, CrewGlobalSettings, CrewThreadMode, ProjectCrewProfile};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::json;

use super::crew_selection::prune_crew_selections;
use super::{AuditRecord, Store, insert_audit};
use crate::error::{CoreError, Result};

pub(super) const GLOBAL_SETTINGS_KEY: &str = "crew_global_settings";
pub(super) const PROJECT_PROFILE_KEY: &str = "crew_profile";
pub(super) const THREAD_MODE_PREFIX: &str = "crew_thread_mode:";
const CHANNEL_WAKE_STATE_KEY: &str = "crew_channel_wake_state";
const CHANNEL_TASK_TURNS_KEY: &str = "crew_channel_task_turns";
const CHANNEL_LAST_LAUNCH_KEY: &str = "crew_channel_last_launch";

pub(super) fn audit_source_for(actor: &str) -> &'static str {
    if actor.starts_with("system:") {
        "system"
    } else {
        "user"
    }
}

pub(super) fn parse_global_settings(raw: &str) -> Result<CrewGlobalSettings> {
    serde_json::from_str::<CrewGlobalSettings>(raw).map_err(|err| {
        CoreError::StoredDataDamaged(format!("corrupted crew_global_settings JSON: {err}"))
    })
}

pub(super) fn parse_project_profile(project_id: &str, raw: &str) -> Result<ProjectCrewProfile> {
    // Preserve missing `execution_policy` and `chief_wake_ceiling` as `None` so legacy
    // records remain identifiable (`CrewPolicyRead.saved_policy == None`, UI legacy view),
    // while `effective_execution_policy` / `effective_chief_wake_ceiling` resolve defaults.
    serde_json::from_str::<ProjectCrewProfile>(raw).map_err(|err| {
        CoreError::StoredDataDamaged(format!(
            "corrupted crew_profile JSON for project '{project_id}': {err}"
        ))
    })
}

pub(super) fn write_global_settings_tx(
    tx: &Transaction<'_>,
    settings: &CrewGlobalSettings,
    encoded: &str,
    actor: &str,
    source: &str,
    selections_pruned: usize,
    mirror: Option<&str>,
) -> Result<()> {
    let mut detail = json!({
        "default_thread_mode": settings.default_thread_mode,
        "auto_setup_new_projects": settings.auto_setup_new_projects,
        "bot_animations": settings.bot_animations,
        "max_parallel_bots": settings.max_parallel_bots,
        "turn_budget": settings.turn_budget,
        "cleanup_worktrees": settings.cleanup_worktrees,
        "chief_comms_mode": settings.chief_comms_mode,
        "roster_count": settings.default_roster.len(),
        "selections_pruned": selections_pruned,
    });
    if let (Some(mirror), Some(obj)) = (mirror, detail.as_object_mut()) {
        obj.insert("mirror".to_owned(), json!(mirror));
    }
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
            detail,
        },
    )?;
    tx.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![GLOBAL_SETTINGS_KEY, encoded],
    )?;
    Ok(())
}

pub(super) fn write_project_profile_tx(
    tx: &Transaction<'_>,
    profile: &ProjectCrewProfile,
    encoded: &str,
    actor: &str,
    source: &str,
    selections_pruned: usize,
    mirror: Option<&str>,
) -> Result<()> {
    let mut detail = json!({
        "state": profile.state,
        "roster_count": profile.roster.len(),
        "stale_reasons_count": profile.stale_reasons.len(),
        "max_parallel_bots": profile.max_parallel_bots,
        "turn_budget": profile.turn_budget,
        "chief_wake_ceiling": profile.chief_wake_ceiling,
        "chief_comms_mode": profile.chief_comms_mode,
        "execution_policy": profile.execution_policy,
        "max_depth": profile.max_depth,
        "selections_pruned": selections_pruned,
    });
    if let (Some(mirror), Some(obj)) = (mirror, detail.as_object_mut()) {
        obj.insert("mirror".to_owned(), json!(mirror));
    }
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
            detail,
        },
    )?;
    tx.execute(
        "INSERT INTO project_preferences (project_id, key, value) VALUES (?1, ?2, ?3)
         ON CONFLICT (project_id, key) DO UPDATE SET value = excluded.value",
        params![profile.project_id, PROJECT_PROFILE_KEY, encoded],
    )?;
    Ok(())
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
        let keep: HashSet<&str> = settings
            .default_roster
            .iter()
            .map(|bot| bot.id.as_str())
            .collect();
        self.commit(|tx, _| {
            let selections_pruned = prune_crew_selections(tx, "global", Some(&keep))?;
            write_global_settings_tx(
                tx,
                settings,
                &encoded,
                actor,
                source,
                selections_pruned,
                None,
            )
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
        Self::crew_thread_mode_in(&self.reader(), thread_id)
    }

    pub(crate) fn crew_thread_mode_in(
        db: &rusqlite::Connection,
        thread_id: &str,
    ) -> Result<Option<CrewThreadMode>> {
        let key = format!("{THREAD_MODE_PREFIX}{thread_id}");
        let sql = "SELECT value FROM settings WHERE key = ?1";
        let raw: Option<String> = db.query_row(sql, [key], |row| row.get(0)).optional()?;
        raw.as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|err| {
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
        let subject = format!("project:{project_id}");
        self.commit(|tx, _| {
            let removed = tx.execute(
                "DELETE FROM project_preferences WHERE project_id = ?1 AND key = ?2",
                params![project_id, PROJECT_PROFILE_KEY],
            )?;
            let selections_pruned = prune_crew_selections(tx, &subject, None)?;
            if removed > 0 || selections_pruned > 0 {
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
                        detail: json!({
                            "deleted": removed,
                            "selections_pruned": selections_pruned,
                        }),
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
        let subject = format!("project:{}", profile.project_id);
        let keep: HashSet<&str> = profile.roster.iter().map(|bot| bot.id.as_str()).collect();
        self.commit(|tx, _| {
            let selections_pruned = prune_crew_selections(tx, &subject, Some(&keep))?;
            write_project_profile_tx(
                tx,
                profile,
                &encoded,
                actor,
                source,
                selections_pruned,
                None,
            )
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
                let subject = format!("project:{}", next.project_id);
                let keep: HashSet<&str> = next.roster.iter().map(|bot| bot.id.as_str()).collect();
                let selections_pruned = prune_crew_selections(tx, &subject, Some(&keep))?;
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
                            "chief_wake_ceiling": next.chief_wake_ceiling,
                            "chief_comms_mode": next.chief_comms_mode,
                            "execution_policy": next.execution_policy,
                            "max_depth": next.max_depth,
                            "selections_pruned": selections_pruned,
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

    /// Persists a queued Region D channel bot task so daemon restarts do not drop unstarted work.
    pub fn enqueue_crew_bot_queue_item(&self, item: &BotQueueItem) -> Result<()> {
        let encoded = serde_json::to_string(item)?;
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO crew_bot_queue (task_id, thread_id, project_id, bot_id, item_json, enqueued_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(task_id) DO UPDATE SET
                   thread_id = excluded.thread_id,
                   project_id = excluded.project_id,
                   bot_id = excluded.bot_id,
                   item_json = excluded.item_json,
                   enqueued_at = excluded.enqueued_at",
                params![
                    item.task_id,
                    item.thread_id,
                    item.project_id,
                    item.bot_id,
                    encoded,
                    item.enqueued_at,
                ],
            )?;
            Ok(())
        })
    }

    /// Replaces one queued Region D channel bot task's persisted item while it is still waiting
    /// (for example after its prompt was edited). Returns `false` when no queued row names
    /// `item.task_id`, because the item already started or was removed.
    pub fn update_crew_bot_queue_item(&self, item: &BotQueueItem) -> Result<bool> {
        let encoded = serde_json::to_string(item)?;
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE crew_bot_queue SET item_json = ?2 WHERE task_id = ?1",
                params![item.task_id, encoded],
            )?;
            Ok(changed == 1)
        })
    }

    /// Removes a single queued Region D channel bot task once execution starts or is cancelled.
    pub fn remove_crew_bot_queue_item(&self, task_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM crew_bot_queue WHERE task_id = ?1",
                params![task_id],
            )?;
            Ok(())
        })
    }

    /// Clears all persisted queued bot tasks for a parent thread (`Stop All`).
    pub fn clear_crew_bot_queue_for_thread(&self, thread_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM crew_bot_queue WHERE thread_id = ?1",
                params![thread_id],
            )?;
            Ok(())
        })
    }

    /// Clears persisted queued bot tasks for a single `(thread_id, bot_id)` session.
    pub fn clear_crew_bot_queue_for_bot(&self, thread_id: &str, bot_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM crew_bot_queue WHERE thread_id = ?1 AND bot_id = ?2",
                params![thread_id, bot_id],
            )?;
            Ok(())
        })
    }

    /// Lists all persisted queued Region D bot tasks in FIFO insertion order (`seq ASC`).
    pub fn list_crew_bot_queue_items(&self) -> Result<Vec<BotQueueItem>> {
        let conn = self.reader();
        let mut stmt = conn.prepare("SELECT item_json FROM crew_bot_queue ORDER BY seq ASC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut items = Vec::new();
        for row in rows {
            let raw = row?;
            let item = serde_json::from_str::<BotQueueItem>(&raw).map_err(|err| {
                CoreError::StoredDataDamaged(format!("corrupted crew_bot_queue JSON: {err}"))
            })?;
            items.push(item);
        }
        Ok(items)
    }

    /// Lists non-archived subagent child threads of `parent_thread_id` matching `"Crew @<bot_id>"`
    /// (newest first) so channel bots reuse their persistent child thread across daemon restarts.
    pub fn find_crew_child_threads(
        &self,
        parent_thread_id: &str,
        bot_id: &str,
    ) -> Result<Vec<String>> {
        let expected_title = format!("Crew @{bot_id}");
        let conn = self.reader();
        let mut stmt = conn.prepare(
            "SELECT id FROM threads
             WHERE parent_thread_id = ?1
               AND relation = 'subagent'
               AND lower(title) = lower(?2)
               AND archived_at IS NULL
             ORDER BY updated_at DESC, created_at DESC",
        )?;
        let rows = stmt.query_map(params![parent_thread_id, expected_title], |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Reads the persisted Chief-of-Staff channel wake coordinator JSON snapshot, if any.
    pub fn crew_channel_wake_state(&self) -> Result<Option<String>> {
        self.setting(CHANNEL_WAKE_STATE_KEY)
    }

    /// Persists or clears (`None`) the Chief-of-Staff channel wake coordinator JSON snapshot.
    pub fn save_crew_channel_wake_state(&self, encoded: Option<&str>) -> Result<()> {
        self.save_crew_setting(CHANNEL_WAKE_STATE_KEY, encoded)
    }

    /// Reads the persisted per-(thread, task) channel turn window counters, if any.
    pub fn crew_channel_task_turns(&self) -> Result<Option<String>> {
        self.setting(CHANNEL_TASK_TURNS_KEY)
    }

    /// Persists or clears the channel task turn window counters snapshot.
    pub fn save_crew_channel_task_turns(&self, encoded: Option<&str>) -> Result<()> {
        self.save_crew_setting(CHANNEL_TASK_TURNS_KEY, encoded)
    }

    /// Reads the persisted bounded last-launch turn snapshots, if any.
    pub fn crew_channel_last_launch(&self) -> Result<Option<String>> {
        self.setting(CHANNEL_LAST_LAUNCH_KEY)
    }

    /// Persists or clears the bounded last-launch turn snapshots.
    pub fn save_crew_channel_last_launch(&self, encoded: Option<&str>) -> Result<()> {
        self.save_crew_setting(CHANNEL_LAST_LAUNCH_KEY, encoded)
    }

    fn save_crew_setting(&self, key: &str, encoded: Option<&str>) -> Result<()> {
        match encoded {
            Some(value) => self.set_setting(key, value),
            None => self.commit(|tx, _| {
                tx.execute("DELETE FROM settings WHERE key = ?1", [key])?;
                Ok(())
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{CrewExecutionMode, CrewExecutionPolicy, ProjectCrewProfileState};

    use super::*;
    use crate::NewProject;
    use crate::testing::TempDir;

    #[test]
    fn legacy_profile_round_trip_preserves_none_fields_and_resolves_continuous_policy() {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("state.db"), "test-epoch").unwrap();
        let project = store
            .add_project(NewProject {
                path: &dir.path().to_string_lossy(),
                name: "Legacy",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let legacy_json = json!({
            "project_id": project.id,
            "state": "ready",
            "roster": [],
            "max_parallel_bots": 4,
            "turn_budget": 40,
            "cleanup_worktrees": true,
            "max_depth": 1
        })
        .to_string();
        store
            .commit(|tx, _| {
                tx.execute(
                    "INSERT INTO project_preferences (project_id, key, value) VALUES (?1, ?2, ?3)",
                    params![project.id, PROJECT_PROFILE_KEY, legacy_json],
                )?;
                Ok(())
            })
            .unwrap();

        let loaded = store
            .project_crew_profile(&project.id)
            .unwrap()
            .expect("legacy profile should load");
        assert_eq!(loaded.state, ProjectCrewProfileState::Ready);
        assert_eq!(loaded.execution_policy, None);
        assert_eq!(loaded.chief_wake_ceiling, None);
        assert_eq!(
            loaded.effective_execution_policy(),
            CrewExecutionPolicy::continuous()
        );
        assert_eq!(loaded.effective_chief_wake_ceiling(), 40);

        let policy = loaded.policy_read();
        assert_eq!(policy.saved_policy, None);
        assert_eq!(policy.effective_policy.mode, CrewExecutionMode::Continuous);
        assert_eq!(policy.chief_wake_ceiling, 40);

        let raw_after: String = store
            .reader()
            .query_row(
                "SELECT value FROM project_preferences WHERE project_id = ?1 AND key = ?2",
                params![project.id, PROJECT_PROFILE_KEY],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!raw_after.contains("execution_policy"));
        assert!(!raw_after.contains("chief_wake_ceiling"));

        // Legacy stored finite object and bare string both decode cleanly as Continuous.
        for legacy_policy in [json!({"version": 1, "mode": "finite"}), json!("finite")] {
            let finite_json = json!({
                "project_id": project.id,
                "state": "ready",
                "roster": [],
                "max_parallel_bots": 4,
                "turn_budget": 40,
                "execution_policy": legacy_policy,
                "cleanup_worktrees": true,
                "max_depth": 1
            })
            .to_string();
            store
                .commit(|tx, _| {
                    tx.execute(
                        "UPDATE project_preferences SET value = ?3 WHERE project_id = ?1 AND key = ?2",
                        params![project.id, PROJECT_PROFILE_KEY, finite_json],
                    )?;
                    Ok(())
                })
                .unwrap();

            let loaded = store
                .project_crew_profile(&project.id)
                .unwrap()
                .expect("legacy finite profile must decode without StoredDataDamaged");
            assert_eq!(
                loaded.execution_policy,
                Some(CrewExecutionPolicy::continuous())
            );
            assert_eq!(
                loaded.effective_execution_policy(),
                CrewExecutionPolicy::continuous()
            );
            assert_eq!(loaded.effective_chief_wake_ceiling(), 40);
        }
    }
}
