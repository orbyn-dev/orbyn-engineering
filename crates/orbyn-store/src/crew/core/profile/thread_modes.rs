//! Read the saved audience for a bounded set of eligible thread choices.
use std::collections::BTreeMap;

use orbyn_contracts::CrewThreadMode;
use rusqlite::params;

use super::Store;
use super::crew_profile::THREAD_MODE_PREFIX;
use crate::error::{CoreError, Result};

impl Store {
    /// Missing IDs are not eligible. Null means the thread exists but has no saved mode.
    pub fn project_thread_modes(
        &self,
        project: &str,
        ids: &[&str],
    ) -> Result<BTreeMap<String, Option<CrewThreadMode>>> {
        if ids.is_empty() || ids.len() > 64 || ids.iter().any(|id| id.is_empty() || id.len() > 128)
        {
            return Err(CoreError::Invalid(
                "Choose 1 to 64 conversation IDs.".into(),
            ));
        }
        // Scope the read and resolve the setting in the same SQLite snapshot.
        let db = self.reader();
        let mut query = db.prepare_cached(
            "SELECT t.id, s.value FROM threads t
             JOIN projects p ON p.id = t.project_id
             LEFT JOIN settings s ON s.key = ?3 || t.id
             WHERE t.project_id = ?1 AND t.id IN (SELECT value FROM json_each(?2))
               AND p.trusted AND p.removed_at IS NULL AND p.scratch = 0
               AND t.archived_at IS NULL AND t.scratch = 0 AND t.removed_project_name IS NULL
               AND (t.relation IS NULL OR t.relation = 'fork')",
        )?;
        let mut rows = query.query(params![
            project,
            serde_json::to_string(ids)?,
            THREAD_MODE_PREFIX
        ])?;
        let mut modes = BTreeMap::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let raw: Option<String> = row.get(1)?;
            let mode = raw
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(|_| {
                    CoreError::StoredDataDamaged("Invalid saved conversation mode.".into())
                })?;
            modes.insert(id, mode);
        }
        Ok(modes)
    }
}
