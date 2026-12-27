//! Policy rules, skill profiles, custom engines and settings.

use orbyn_contracts::{
    ActionKind, CreatePolicyRule, CustomEngine, EngineAgent, ModelSelection, PolicyEffect,
    PolicyRule, SkillProfile,
};
use rusqlite::{OptionalExtension, Row, params};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::util::{new_id, now};
use crate::{AuditRecord, Store, insert_audit, parse_json, parse_wire, wire_name};

/// The settings key of one Crew bot's versioned selection record.
pub(crate) fn crew_selection_key(subject: &str, bot_id: &str) -> String {
    format!("crew_selection:{subject}:{bot_id}")
}

/// The settings key prefix for every selection record in one subject.
pub(crate) fn crew_selection_prefix(subject: &str) -> String {
    format!("crew_selection:{subject}:")
}

fn rule_row(row: &Row<'_>) -> rusqlite::Result<PolicyRule> {
    Ok(PolicyRule {
        id: row.get("id")?,
        effect: parse_wire::<PolicyEffect>(1, row.get("effect")?)?,
        kind: parse_wire::<ActionKind>(2, row.get("kind")?)?,
        pattern: row.get("pattern")?,
        engine: row.get("engine")?,
        note: row.get("note")?,
        created_at: row.get("created_at")?,
    })
}

fn profile_row(row: &Row<'_>) -> rusqlite::Result<SkillProfile> {
    let skills: String = row.get("skills")?;
    Ok(SkillProfile {
        id: row.get("id")?,
        name: row.get("name")?,
        skills: parse_json(2, &skills)?,
    })
}

fn engine_row(row: &Row<'_>) -> rusqlite::Result<CustomEngine> {
    let args: String = row.get("args")?;
    Ok(CustomEngine {
        id: row.get("id")?,
        name: row.get("name")?,
        tier: parse_wire(2, row.get("tier")?)?,
        target: row.get("target")?,
        args: parse_json(4, &args)?,
    })
}

impl Store {
    pub fn list_rules(&self) -> Result<Vec<PolicyRule>> {
        let conn = self.reader();
        let mut statement =
            conn.prepare_cached("SELECT * FROM policy_rules ORDER BY created_at")?;
        let rows = statement.query_map([], rule_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn add_rule(&self, rule: &CreatePolicyRule, actor: &str) -> Result<PolicyRule> {
        let id = new_id();
        let stamp = now();
        self.commit(|tx, _| {
            insert_audit(
                tx,
                &AuditRecord {
                    actor: actor.to_owned(),
                    action: "policy.add".into(),
                    target: rule.pattern.clone(),
                    decision: Some(rule.effect),
                    source: "user".into(),
                    thread_id: None,
                    run_id: None,
                    detail: serde_json::json!({ "kind": rule.kind, "engine": rule.engine }),
                },
            )?;
            tx.execute(
                "INSERT INTO policy_rules (id, effect, kind, pattern, engine, note, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    wire_name(rule.effect)?,
                    wire_name(rule.kind)?,
                    rule.pattern,
                    rule.engine,
                    rule.note,
                    stamp
                ],
            )?;
            Ok(())
        })?;
        Ok(PolicyRule {
            id,
            effect: rule.effect,
            kind: rule.kind,
            pattern: rule.pattern.clone(),
            engine: rule.engine.clone(),
            note: rule.note.clone(),
            created_at: stamp,
        })
    }

    pub fn delete_rule(&self, id: &str, actor: &str) -> Result<()> {
        self.commit(|tx, _| {
            let pattern: String = tx
                .query_row(
                    "SELECT pattern FROM policy_rules WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| CoreError::NotFound("policy rule".into()))?;
            insert_audit(
                tx,
                &AuditRecord {
                    actor: actor.to_owned(),
                    action: "policy.delete".into(),
                    target: pattern,
                    decision: None,
                    source: "user".into(),
                    thread_id: None,
                    run_id: None,
                    detail: Value::Null,
                },
            )?;
            tx.execute("DELETE FROM policy_rules WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    pub fn list_profiles(&self) -> Result<Vec<SkillProfile>> {
        let conn = self.reader();
        let mut statement = conn.prepare("SELECT * FROM skill_profiles ORDER BY name")?;
        let rows = statement.query_map([], profile_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn profile(&self, id: &str) -> Result<Option<SkillProfile>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT * FROM skill_profiles WHERE id = ?1",
                [id],
                profile_row,
            )
            .optional()?)
    }

    pub fn save_profile(&self, profile: &SkillProfile) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO skill_profiles (id, name, skills) VALUES (?1, ?2, ?3)
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name, skills = excluded.skills",
                params![
                    profile.id,
                    profile.name,
                    serde_json::to_string(&profile.skills)?
                ],
            )?;
            Ok(())
        })
    }

    pub fn delete_profile(&self, id: &str) -> Result<()> {
        self.commit(|tx, _| {
            let deleted = tx.execute("DELETE FROM skill_profiles WHERE id = ?1", [id])?;
            if deleted == 0 {
                return Err(CoreError::NotFound("skill profile".into()));
            }
            Ok(())
        })
    }

    pub fn list_custom_engines(&self) -> Result<Vec<CustomEngine>> {
        let conn = self.reader();
        let mut statement = conn.prepare("SELECT * FROM custom_engines ORDER BY name")?;
        let rows = statement.query_map([], engine_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn save_custom_engine(&self, engine: &CustomEngine, actor: &str) -> Result<()> {
        self.commit(|tx, _| {
            insert_audit(
                tx,
                &AuditRecord {
                    actor: actor.to_owned(),
                    action: "engine.add".into(),
                    target: engine.target.clone(),
                    decision: None,
                    source: "user".into(),
                    thread_id: None,
                    run_id: None,
                    detail: serde_json::json!({ "id": engine.id, "tier": engine.tier }),
                },
            )?;
            tx.execute(
                "INSERT INTO custom_engines (id, name, tier, target, args)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name, tier = excluded.tier,
                    target = excluded.target, args = excluded.args",
                params![
                    engine.id,
                    engine.name,
                    wire_name(engine.tier)?,
                    engine.target,
                    serde_json::to_string(&engine.args)?
                ],
            )?;
            Ok(())
        })
    }

    pub fn delete_custom_engine(&self, id: &str, actor: &str) -> Result<()> {
        self.commit(|tx, _| {
            insert_audit(
                tx,
                &AuditRecord {
                    actor: actor.to_owned(),
                    action: "engine.delete".into(),
                    target: id.to_owned(),
                    decision: None,
                    source: "user".into(),
                    thread_id: None,
                    run_id: None,
                    detail: Value::Null,
                },
            )?;
            // In the same transaction as the delete, so a run cannot be admitted in between.
            let active: i64 = tx.query_row(
                &format!(
                    "SELECT COUNT(*) FROM runs WHERE engine = ?1 AND state IN {}",
                    crate::ACTIVE_STATES
                ),
                [id],
                |row| row.get(0),
            )?;
            let deleted = tx.execute("DELETE FROM custom_engines WHERE id = ?1", [id])?;
            if deleted == 0 {
                return Err(CoreError::NotFound("engine".into()));
            }
            if active > 0 {
                return Err(CoreError::EngineBusy(id.to_owned()));
            }
            Ok(())
        })
    }

    pub fn project_preferences(&self, project_id: &str) -> Result<Vec<(String, String)>> {
        let conn = self.reader();
        let mut statement =
            conn.prepare("SELECT key, value FROM project_preferences WHERE project_id = ?1")?;
        let rows = statement.query_map([project_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Database size and what `VACUUM` would give back.
    pub fn database_storage(&self) -> Result<(u64, u64)> {
        let conn = self.reader();
        let read_count = |pragma: &str| {
            conn.query_row(pragma, [], |row| {
                let value: i64 = row.get(0)?;
                u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, value))
            })
        };
        let page = read_count("PRAGMA page_size")?;
        let pages = read_count("PRAGMA page_count")?;
        let free = read_count("PRAGMA freelist_count")?;
        Ok((page * pages, page * free))
    }

    pub fn repair_database(&self) -> Result<()> {
        self.writer().execute_batch("VACUUM")?;
        Ok(())
    }

    /// What an engine last said its slash commands are.
    pub fn engine_commands(&self, engine: &str) -> Result<Vec<(String, String)>> {
        let Some(text) = self.setting(&format!("engine_commands:{engine}"))? else {
            return Ok(Vec::new());
        };
        serde_json::from_str(&text).map_err(|error| {
            CoreError::StoredDataDamaged(format!(
                "corrupted engine commands JSON for '{engine}': {error}"
            ))
        })
    }

    fn engine_commands_or_reset(&self, engine: &str) -> Result<Vec<(String, String)>> {
        match self.engine_commands(engine) {
            Ok(known) => Ok(known),
            Err(CoreError::StoredDataDamaged(error)) => {
                tracing::warn!(
                    %engine,
                    %error,
                    "resetting damaged engine_commands cache on update"
                );
                Ok(Vec::new())
            }
            Err(error) => Err(error),
        }
    }

    /// Keeps a description the engine gave before when this list has none, because
    /// a session's init frame names commands without describing them.
    pub fn set_engine_commands(&self, engine: &str, commands: &[(String, String)]) -> Result<()> {
        let known = self.engine_commands_or_reset(engine)?;
        let merged: Vec<(String, String)> = commands
            .iter()
            .map(|(name, description)| {
                let kept = known
                    .iter()
                    .find(|(old, _)| old == name && description.is_empty())
                    .map_or(description, |(_, old)| old);
                (name.clone(), kept.clone())
            })
            .collect();
        self.set_setting(
            &format!("engine_commands:{engine}"),
            &serde_json::to_string(&merged)?,
        )
    }

    /// Adds what a capability read reports. It runs in an empty folder, so a project's
    /// own commands from a session's list stay, and only a session can remove one.
    pub fn add_engine_commands(&self, engine: &str, commands: &[(String, String)]) -> Result<()> {
        let mut known = self.engine_commands_or_reset(engine)?;
        for (name, description) in commands {
            match known.iter_mut().find(|(old, _)| old == name) {
                Some(entry) => entry.1.clone_from(description),
                None => known.push((name.clone(), description.clone())),
            }
        }
        self.set_setting(
            &format!("engine_commands:{engine}"),
            &serde_json::to_string(&known)?,
        )
    }

    /// Subagents an engine last said it has.
    pub fn engine_agents(&self, engine: &str) -> Result<Vec<EngineAgent>> {
        let Some(text) = self.setting(&format!("engine_agents:{engine}"))? else {
            return Ok(Vec::new());
        };
        serde_json::from_str(&text).map_err(|error| {
            CoreError::StoredDataDamaged(format!(
                "corrupted engine agents JSON for '{engine}': {error}"
            ))
        })
    }

    pub fn set_engine_agents(&self, engine: &str, agents: &[EngineAgent]) -> Result<()> {
        self.set_setting(
            &format!("engine_agents:{engine}"),
            &serde_json::to_string(agents)?,
        )
    }

    /// A Crew bot's versioned selection record, keyed by its subject (`global` or
    /// `project:<id>`) and bot id. Its legacy provider/model/effort fields stay the fallback
    /// when no record is stored, and the record is ignored if a rollback changed them.
    pub fn crew_bot_selection(
        &self,
        subject: &str,
        bot_id: &str,
    ) -> Result<Option<orbyn_contracts::SelectionRecord>> {
        let Some(text) = self.setting(&crew_selection_key(subject, bot_id))? else {
            return Ok(None);
        };
        serde_json::from_str(&text).map(Some).map_err(|error| {
            CoreError::StoredDataDamaged(format!(
                "corrupted crew selection JSON for '{subject}/{bot_id}': {error}"
            ))
        })
    }

    /// Writes a Crew bot's versioned selection record, or clears it with `None` so a rollback
    /// to the legacy fields reads cleanly.
    pub fn set_crew_bot_selection(
        &self,
        subject: &str,
        bot_id: &str,
        selection: Option<&orbyn_contracts::SelectionRecord>,
    ) -> Result<()> {
        let key = crew_selection_key(subject, bot_id);
        match selection {
            Some(record) => self.set_setting(&key, &serde_json::to_string(record)?),
            None => self.commit(|tx, _| {
                tx.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
                Ok(())
            }),
        }
    }

    /// What was last chosen on an engine.
    pub fn remembered_selection(&self, engine: &str) -> Result<ModelSelection> {
        let Some(text) = self.setting(&format!("engine_selection:{engine}"))? else {
            return Ok(ModelSelection::default());
        };
        serde_json::from_str(&text).map_err(|error| {
            CoreError::StoredDataDamaged(format!(
                "corrupted engine selection JSON for '{engine}': {error}"
            ))
        })
    }

    pub fn remember_selection(&self, engine: &str, selection: &ModelSelection) -> Result<()> {
        self.set_setting(
            &format!("engine_selection:{engine}"),
            &serde_json::to_string(selection)?,
        )
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .reader()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.set_settings_atomic(&[(key, value)])
    }

    /// Read the registry and its companion from one SQLite snapshot.
    pub fn setting_pair(
        &self,
        key: &str,
        companion: &str,
    ) -> Result<(Option<String>, Option<String>)> {
        Ok(self.reader().query_row(
            "SELECT (SELECT value FROM settings WHERE key = ?1),
                    (SELECT value FROM settings WHERE key = ?2)",
            params![key, companion],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    }

    /// A failure writing any member rolls back the entire group.
    pub fn set_settings_atomic(&self, entries: &[(&str, &str)]) -> Result<()> {
        self.commit(|tx, _| {
            for &(key, value) in entries {
                tx.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                    params![key, value],
                )?;
            }
            Ok(())
        })
    }

    /// Atomically reads `key`, passes its current value to `update`, and writes back the
    /// returned value inside a single transaction if `Some`. Returns whether a write occurred.
    pub fn update_setting(
        &self,
        key: &str,
        update: impl FnOnce(Option<String>) -> Option<String>,
    ) -> Result<bool> {
        self.commit(|tx, _| {
            let current: Option<String> = tx
                .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                    row.get(0)
                })
                .optional()?;
            let Some(next) = update(current) else {
                return Ok(false);
            };
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![key, next],
            )?;
            Ok(true)
        })
    }
}

#[test]
fn failed_companion_write_rolls_back_first_setting() {
    let fixture = crate::tests::fixture();
    let store = &fixture.store;
    store.set_setting("profiles", "before").unwrap();
    store
        .writer()
        .execute_batch(
            "CREATE TEMP TRIGGER fail_companion BEFORE INSERT ON settings
         WHEN NEW.key = 'companion' BEGIN SELECT RAISE(ABORT, 'test'); END;",
        )
        .unwrap();
    assert!(
        store
            .set_settings_atomic(&[("profiles", "after"), ("companion", "new")])
            .is_err()
    );
    assert_eq!(
        store.setting_pair("profiles", "companion").unwrap(),
        (Some("before".into()), None)
    );
}
