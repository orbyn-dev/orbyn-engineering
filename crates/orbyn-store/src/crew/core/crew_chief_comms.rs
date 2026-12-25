//! Per-thread Chief communication mode preference storage (`crew_chief_comms_mode:<thread_id>`).

use orbyn_contracts::ChiefCommsMode;
use rusqlite::{OptionalExtension, params};
use serde_json::json;

use super::crew_profile::audit_source_for;
use super::{AuditRecord, Store, insert_audit};
use crate::error::{CoreError, Result};

const THREAD_CHIEF_COMMS_MODE_PREFIX: &str = "crew_chief_comms_mode:";

impl Store {
    /// Reads the per-thread Chief communication mode override for `thread_id`, if any.
    pub fn crew_thread_chief_comms_mode(&self, thread_id: &str) -> Result<Option<ChiefCommsMode>> {
        let key = format!("{THREAD_CHIEF_COMMS_MODE_PREFIX}{thread_id}");
        let Some(raw) = self.setting(&key)? else {
            return Ok(None);
        };
        serde_json::from_str(&raw).map(Some).map_err(|err| {
            CoreError::StoredDataDamaged(format!(
                "corrupted crew chief comms mode JSON for '{thread_id}': {err}"
            ))
        })
    }

    /// Persists or clears (`None`) the per-thread Chief communication mode override for
    /// `thread_id`, writing `crew.chief_comms.mode_changed` before mutation in the same tx.
    pub fn set_crew_thread_chief_comms_mode(
        &self,
        thread_id: &str,
        mode: Option<ChiefCommsMode>,
        actor: &str,
    ) -> Result<()> {
        let key = format!("{THREAD_CHIEF_COMMS_MODE_PREFIX}{thread_id}");
        let encoded = mode.map(|m| serde_json::to_string(&m)).transpose()?;
        let source = audit_source_for(actor);
        self.commit(|tx, _| {
            let previous: Option<ChiefCommsMode> = tx
                .query_row("SELECT value FROM settings WHERE key = ?1", [&key], |row| {
                    row.get::<_, String>(0)
                })
                .optional()?
                .map(|raw| {
                    serde_json::from_str(&raw).map_err(|err| {
                        CoreError::StoredDataDamaged(format!(
                            "corrupted crew chief comms mode JSON for '{thread_id}': {err}"
                        ))
                    })
                })
                .transpose()?;
            insert_audit(
                tx,
                &AuditRecord {
                    actor: actor.to_owned(),
                    action: "crew.chief_comms.mode_changed".to_owned(),
                    target: thread_id.to_owned(),
                    decision: None,
                    source: source.to_owned(),
                    thread_id: Some(thread_id.to_owned()),
                    run_id: None,
                    detail: json!({
                        "thread_id": thread_id,
                        "previous_mode": previous,
                        "new_mode": mode,
                    }),
                },
            )?;
            match encoded.as_deref() {
                Some(value) => {
                    tx.execute(
                        "INSERT INTO settings (key, value) VALUES (?1, ?2)
                         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                        params![key, value],
                    )?;
                }
                None => {
                    tx.execute("DELETE FROM settings WHERE key = ?1", [&key])?;
                }
            }
            Ok(())
        })
    }
}
