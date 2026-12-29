//! Atomic bulk feature-watcher toggles preserve health state and evidence.
use orbyn_contracts::CrewFeatureHealth;
use rusqlite::params;
use serde_json::json;

use super::{audit, check_trusted_conn, list_features_in_conn};
use crate::Store;
use crate::error::Result;

impl Store {
    /// Sets every feature watcher in one project in a single transaction so a bulk
    /// pause/resume cannot race its own per-row writes.
    pub fn set_all_crew_feature_watchers_enabled(
        &self,
        project_id: &str,
        enabled: bool,
        actor: &str,
        updated_at: &str,
    ) -> Result<Vec<CrewFeatureHealth>> {
        self.commit(|tx, _| {
            check_trusted_conn(tx, project_id)?;
            let features = list_features_in_conn(tx, project_id)?;
            audit(
                tx,
                project_id,
                "set_all_watchers",
                actor,
                json!({
                    "watcherEnabled": enabled,
                    "featureCount": features.len(),
                }),
            )?;
            tx.execute(
                "UPDATE crew_feature_health
                 SET watcher_enabled = ?1, updated_at = ?2
                 WHERE project_id = ?3",
                params![i64::from(enabled), updated_at, project_id],
            )?;
            list_features_in_conn(tx, project_id)
        })
    }
}
