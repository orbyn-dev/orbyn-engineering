//! Cached peer device usage snapshots at rest (migration 116).

use rusqlite::{Row, params};

use super::Store;
use crate::error::Result;
use crate::util::now;

/// One peer device's cached usage snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredPeerUsageSnapshot {
    pub device_id: String,
    pub device_name: String,
    pub os: String,
    pub scanned_at: String,
    pub payload: String,
    pub updated_at: String,
}

fn snapshot_row(row: &Row<'_>) -> rusqlite::Result<StoredPeerUsageSnapshot> {
    Ok(StoredPeerUsageSnapshot {
        device_id: row.get("device_id")?,
        device_name: row.get("device_name")?,
        os: row.get("os")?,
        scanned_at: row.get("scanned_at")?,
        payload: row.get("payload")?,
        updated_at: row.get("updated_at")?,
    })
}

impl Store {
    /// Stores or replaces one peer device's usage snapshot.
    pub fn upsert_peer_usage_snapshot(
        &self,
        device_id: &str,
        device_name: &str,
        os: &str,
        scanned_at: &str,
        payload_json: &str,
    ) -> Result<()> {
        let updated_at = now();
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO peer_usage_snapshots
                     (device_id, device_name, os, scanned_at, payload, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(device_id) DO UPDATE SET
                     device_name = excluded.device_name,
                     os = excluded.os,
                     scanned_at = excluded.scanned_at,
                     payload = excluded.payload,
                     updated_at = excluded.updated_at",
                params![
                    device_id,
                    device_name,
                    os,
                    scanned_at,
                    payload_json,
                    updated_at
                ],
            )?;
            Ok(())
        })
    }

    /// Lists all cached peer usage snapshots ordered by device name, then device id.
    pub fn list_peer_usage_snapshots(&self) -> Result<Vec<StoredPeerUsageSnapshot>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT device_id, device_name, os, scanned_at, payload, updated_at
             FROM peer_usage_snapshots
             ORDER BY device_name ASC, device_id ASC",
        )?;
        let rows = statement.query_map([], snapshot_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Deletes one peer device's cached usage snapshot, if present.
    pub fn delete_peer_usage_snapshot(&self, device_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM peer_usage_snapshots WHERE device_id = ?1",
                [device_id],
            )?;
            Ok(())
        })
    }

    /// Removes all cached peer usage snapshots.
    pub fn clear_peer_usage_snapshots(&self) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute("DELETE FROM peer_usage_snapshots", [])?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn open() -> (TempDir, Store) {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
        (dir, store)
    }

    #[test]
    fn upsert_overwrite_list_ordering_delete_and_clear() {
        let (_dir, store) = open();
        assert!(store.list_peer_usage_snapshots().unwrap().is_empty());

        store
            .upsert_peer_usage_snapshot(
                "dev-b",
                "Workstation",
                "linux",
                "2026-12-01T10:00:00Z",
                r#"{"engines":[]}"#,
            )
            .unwrap();
        store
            .upsert_peer_usage_snapshot(
                "dev-a",
                "Alpha Laptop",
                "macos",
                "2026-12-01T09:00:00Z",
                r#"{"engines":["claude"]}"#,
            )
            .unwrap();
        store
            .upsert_peer_usage_snapshot(
                "dev-c",
                "Alpha Laptop",
                "windows",
                "2026-12-01T11:00:00Z",
                r#"{"engines":["codex"]}"#,
            )
            .unwrap();

        let listed = store.list_peer_usage_snapshots().unwrap();
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0].device_id, "dev-a");
        assert_eq!(listed[1].device_id, "dev-c");
        assert_eq!(listed[2].device_id, "dev-b");
        assert_eq!(listed[0].device_name, "Alpha Laptop");
        assert_eq!(listed[0].os, "macos");
        assert_eq!(listed[0].scanned_at, "2026-12-01T09:00:00Z");
        assert_eq!(listed[0].payload, r#"{"engines":["claude"]}"#);
        assert!(!listed[0].updated_at.is_empty());

        // Overwrite existing device updates fields without creating a duplicate row.
        store
            .upsert_peer_usage_snapshot(
                "dev-b",
                "Zeta Rig",
                "linux",
                "2026-12-02T12:00:00Z",
                r#"{"engines":["gemini"]}"#,
            )
            .unwrap();
        let after_overwrite = store.list_peer_usage_snapshots().unwrap();
        assert_eq!(after_overwrite.len(), 3);
        let updated = &after_overwrite[2];
        assert_eq!(updated.device_id, "dev-b");
        assert_eq!(updated.device_name, "Zeta Rig");
        assert_eq!(updated.scanned_at, "2026-12-02T12:00:00Z");
        assert_eq!(updated.payload, r#"{"engines":["gemini"]}"#);

        // Delete one snapshot; deleting a non-existent id is a no-op.
        store.delete_peer_usage_snapshot("dev-c").unwrap();
        store.delete_peer_usage_snapshot("missing").unwrap();
        let after_delete = store.list_peer_usage_snapshots().unwrap();
        let ids: Vec<&str> = after_delete.iter().map(|s| s.device_id.as_str()).collect();
        assert_eq!(ids, vec!["dev-a", "dev-b"]);

        // Clear removes all remaining rows.
        store.clear_peer_usage_snapshots().unwrap();
        assert!(store.list_peer_usage_snapshots().unwrap().is_empty());
    }
}
