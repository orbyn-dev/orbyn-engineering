//! Version 2 Crew selection persistence: record writes, legacy mirror and audit in one
//! transaction, plus stale-record pruning when rosters change.

use std::collections::HashSet;

use orbyn_contracts::{BotEffort, CrewGlobalSettings, ProjectCrewProfile, SelectionRecord};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::json;

use super::crew_profile::{
    GLOBAL_SETTINGS_KEY, PROJECT_PROFILE_KEY, audit_source_for, parse_global_settings,
    parse_project_profile,
};
use super::{AuditRecord, Store, insert_audit};
use crate::error::{CoreError, Result};
use crate::projects::catalog::{crew_selection_key, crew_selection_prefix};

/// The audit row for one selection record save or clear. Selection records carry no secrets;
/// the detail names the provider/model/effort/option keys only.
fn selection_audit(
    actor: &str,
    source: &str,
    subject: &str,
    bot_id: &str,
    selection: Option<&SelectionRecord>,
) -> AuditRecord {
    let (action, detail) = match selection {
        Some(record) => (
            "crew.bot_selection.save",
            json!({
                "subject": subject,
                "bot_id": bot_id,
                "version": record.version,
                "provider": record.provider,
                "model": record.model,
                "effort": record.effort.as_ref().map(|value| value.id.clone()),
                "option_keys": record.options.keys().cloned().collect::<Vec<_>>(),
                "has_legacy_original": record.legacy_original.is_some(),
            }),
        ),
        None => (
            "crew.bot_selection.clear",
            json!({ "subject": subject, "bot_id": bot_id }),
        ),
    };
    AuditRecord {
        actor: actor.to_owned(),
        action: action.to_owned(),
        target: format!("crew_selection:{subject}:{bot_id}"),
        decision: None,
        source: source.to_owned(),
        thread_id: None,
        run_id: None,
        detail,
    }
}

/// Removes selection records for bots no longer in the roster (or every record of a reset/deleted
/// subject), so a later bot with the same id cannot inherit a stale choice.
pub(super) fn prune_crew_selections(
    tx: &Transaction<'_>,
    subject: &str,
    keep: Option<&HashSet<&str>>,
) -> Result<usize> {
    let prefix = crew_selection_prefix(subject);
    let keys: Vec<String> = {
        let mut statement =
            tx.prepare("SELECT key FROM settings WHERE substr(key, 1, length(?1)) = ?1")?;
        statement
            .query_map([&prefix], |row| row.get(0))?
            .collect::<std::result::Result<_, _>>()?
    };
    let mut removed = 0;
    for key in keys {
        let retained = keep.is_some_and(|keep| {
            key.strip_prefix(&prefix)
                .is_some_and(|bot_id| keep.contains(bot_id))
        });
        if !retained {
            tx.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Removes every v2 selection record stored for a project, so a removed/deleted project cannot
/// leave a record behind that a later project with the same id would inherit. Called inside the
/// project-removal/deletion transaction.
pub(crate) fn prune_project_crew_selections(
    tx: &Transaction<'_>,
    project_id: &str,
) -> Result<usize> {
    prune_crew_selections(tx, &format!("project:{project_id}"), None)
}

/// Writes or clears one selection record and its audit row inside an existing transaction.
fn write_crew_selection(
    tx: &Transaction<'_>,
    subject: &str,
    bot_id: &str,
    selection: Option<&SelectionRecord>,
    actor: &str,
    source: &str,
) -> Result<()> {
    let key = crew_selection_key(subject, bot_id);
    match selection {
        Some(record) => {
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![key, serde_json::to_string(record)?],
            )?;
        }
        None => {
            tx.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
        }
    }
    insert_audit(
        tx,
        &selection_audit(actor, source, subject, bot_id, selection),
    )?;
    Ok(())
}

impl Store {
    /// Saves or clears one project bot's version 2 selection record together with the legacy
    /// provider/model/effort mirror in the project profile, in one transaction. The selected
    /// record and the mirror can never diverge, and a concurrent bot removal rolls the selection
    /// write back instead of deleting a previously valid record.
    pub fn save_project_crew_selection(
        &self,
        project_id: &str,
        bot_id: &str,
        selection: Option<&SelectionRecord>,
        mirror: Option<(&str, &str, BotEffort)>,
        actor: &str,
    ) -> Result<()> {
        let subject = format!("project:{project_id}");
        let source = audit_source_for(actor);
        self.commit(|tx, _| {
            if let Some((provider, model, effort)) = mirror {
                let raw: Option<String> = tx
                    .query_row(
                        "SELECT value FROM project_preferences WHERE project_id = ?1 AND key = ?2",
                        params![project_id, PROJECT_PROFILE_KEY],
                        |row| row.get(0),
                    )
                    .optional()?;
                let mut profile = match raw.as_deref() {
                    Some(text) => parse_project_profile(project_id, text)?,
                    None => ProjectCrewProfile::unconfigured(project_id),
                };
                let Some(stored) = profile.roster.iter_mut().find(|bot| bot.id == bot_id) else {
                    return Err(CoreError::NotFound(format!("Crew bot '{bot_id}'")));
                };
                let changed = stored.provider != provider
                    || stored.model != model
                    || stored.effort != effort;
                if changed {
                    stored.provider = provider.to_owned();
                    stored.model = model.to_owned();
                    stored.effort = effort;
                    profile.updated_at = Some(crate::util::now());
                }
                let keep: HashSet<&str> =
                    profile.roster.iter().map(|bot| bot.id.as_str()).collect();
                let selections_pruned = prune_crew_selections(tx, &subject, Some(&keep))?;
                if changed {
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
                                "chief_wake_ceiling": profile.chief_wake_ceiling,
                                "execution_policy": profile.execution_policy,
                                "max_depth": profile.max_depth,
                                "mirror": "selection",
                                "selections_pruned": selections_pruned,
                            }),
                        },
                    )?;
                    tx.execute(
                        "INSERT INTO project_preferences (project_id, key, value) VALUES (?1, ?2, ?3)
                         ON CONFLICT (project_id, key) DO UPDATE SET value = excluded.value",
                        params![
                            profile.project_id,
                            PROJECT_PROFILE_KEY,
                            serde_json::to_string(&profile)?,
                        ],
                    )?;
                }
            }
            write_crew_selection(tx, &subject, bot_id, selection, actor, source)
        })
    }

    /// Saves or clears one global default-roster bot's version 2 selection record together with
    /// its legacy mirror inside the global settings blob, in one transaction. This serializes the
    /// whole-settings read-modify-write with other global saves and never loses either update.
    pub fn save_global_crew_selection(
        &self,
        bot_id: &str,
        selection: Option<&SelectionRecord>,
        mirror: Option<(&str, &str, BotEffort)>,
        actor: &str,
    ) -> Result<()> {
        let source = audit_source_for(actor);
        self.commit(|tx, _| {
            if let Some((provider, model, effort)) = mirror {
                let raw: Option<String> = tx
                    .query_row(
                        "SELECT value FROM settings WHERE key = ?1",
                        [GLOBAL_SETTINGS_KEY],
                        |row| row.get(0),
                    )
                    .optional()?;
                let mut settings = match raw.as_deref() {
                    Some(text) => parse_global_settings(text)?,
                    None => CrewGlobalSettings::default(),
                };
                let Some(stored) = settings
                    .default_roster
                    .iter_mut()
                    .find(|bot| bot.id == bot_id)
                else {
                    return Err(CoreError::NotFound(format!("Crew bot '{bot_id}'")));
                };
                let changed =
                    stored.provider != provider || stored.model != model || stored.effort != effort;
                if changed {
                    stored.provider = provider.to_owned();
                    stored.model = model.to_owned();
                    stored.effort = effort;
                }
                let keep: HashSet<&str> = settings
                    .default_roster
                    .iter()
                    .map(|bot| bot.id.as_str())
                    .collect();
                let selections_pruned = prune_crew_selections(tx, "global", Some(&keep))?;
                if changed {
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
                                "mirror": "selection",
                                "selections_pruned": selections_pruned,
                            }),
                        },
                    )?;
                    tx.execute(
                        "INSERT INTO settings (key, value) VALUES (?1, ?2)
                         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                        params![GLOBAL_SETTINGS_KEY, serde_json::to_string(&settings)?],
                    )?;
                }
            }
            write_crew_selection(tx, "global", bot_id, selection, actor, source)
        })
    }
}
