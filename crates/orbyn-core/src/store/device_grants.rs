//! Thread-scoped agent-device grants (H27). A grant covers one device in one
//! thread only; the primary key is `(thread_id, device_id)`, so it never grows
//! into a wider permission. Archiving or deleting a thread drops its grants.

use orbyn_contracts::PolicyEffect;
use rusqlite::{OptionalExtension, Row, Transaction, params};

use super::{AuditRecord, Store, insert_audit};
use crate::error::Result;
use crate::util::now;

/// One stored thread grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceGrant {
    pub thread_id: String,
    pub device_id: String,
    pub agent: String,
    pub granted_at: String,
}

fn grant_row(row: &Row<'_>) -> rusqlite::Result<DeviceGrant> {
    Ok(DeviceGrant {
        thread_id: row.get("thread_id")?,
        device_id: row.get("device_id")?,
        agent: row.get("agent")?,
        granted_at: row.get("granted_at")?,
    })
}

/// Adds or refreshes one thread grant inside a decision's transaction. The
/// decision's own audit row is written by that transaction, so this adds none.
pub(super) fn grant_in(
    tx: &Transaction<'_>,
    thread_id: &str,
    device_id: &str,
    agent: &str,
    granted_at: &str,
) -> Result<()> {
    tx.execute(
        "INSERT INTO agent_device_grants (thread_id, device_id, agent, granted_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(thread_id, device_id) DO UPDATE SET
             agent = excluded.agent, granted_at = excluded.granted_at",
        params![thread_id, device_id, agent, granted_at],
    )?;
    Ok(())
}

/// Drops every grant of a thread inside the caller's transaction, for archiving
/// and deleting. The thread's own life-cycle audit row covers the change.
pub(super) fn delete_thread_grants(tx: &Transaction<'_>, thread_id: &str) -> Result<usize> {
    Ok(tx.execute(
        "DELETE FROM agent_device_grants WHERE thread_id = ?1",
        [thread_id],
    )?)
}

/// Reads one grant by the only key a grant has: its thread and its device.
fn read_grant(
    conn: &rusqlite::Connection,
    thread_id: &str,
    device_id: &str,
) -> Result<Option<DeviceGrant>> {
    Ok(conn
        .query_row(
            "SELECT thread_id, device_id, agent, granted_at FROM agent_device_grants
             WHERE thread_id = ?1 AND device_id = ?2",
            params![thread_id, device_id],
            grant_row,
        )
        .optional()?)
}

impl Store {
    /// Stores a thread grant. The gate's decision path writes its own audit row
    /// in the same transaction; this entry point is for tests and repair.
    pub fn insert_device_grant(&self, thread_id: &str, device_id: &str, agent: &str) -> Result<()> {
        self.commit(|tx, _| {
            grant_in(tx, thread_id, device_id, agent, &now())?;
            Ok(())
        })
    }

    /// The grant for this thread and this device, if any.
    pub fn device_grant(&self, thread_id: &str, device_id: &str) -> Result<Option<DeviceGrant>> {
        read_grant(&self.reader(), thread_id, device_id)
    }

    /// Revokes one thread's grant for one device. False when there was none.
    pub fn revoke_device_grant(
        &self,
        thread_id: &str,
        device_id: &str,
        actor: &str,
    ) -> Result<bool> {
        self.commit(|tx, _| {
            let Some(grant) = read_grant(tx, thread_id, device_id)? else {
                return Ok(false);
            };
            delete_one(tx, thread_id, device_id)?;
            audit_revoke(tx, actor, &grant)?;
            Ok(true)
        })
    }

    /// Revokes every device grant a thread holds. Returns how many rows went.
    pub fn revoke_thread_device_grants(&self, thread_id: &str, actor: &str) -> Result<usize> {
        self.commit(|tx, _| {
            let grants = grants_for_thread(tx, thread_id)?;
            delete_thread_grants(tx, thread_id)?;
            for grant in &grants {
                audit_revoke(tx, actor, grant)?;
            }
            Ok(grants.len())
        })
    }

    /// Revokes every device grant on this computer. Returns how many rows went.
    pub fn revoke_all_device_grants(&self, actor: &str) -> Result<usize> {
        self.commit(|tx, _| {
            let grants = all_grants(tx)?;
            tx.execute("DELETE FROM agent_device_grants", [])?;
            for grant in &grants {
                audit_revoke(tx, actor, grant)?;
            }
            Ok(grants.len())
        })
    }
}

fn delete_one(tx: &Transaction<'_>, thread_id: &str, device_id: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM agent_device_grants WHERE thread_id = ?1 AND device_id = ?2",
        params![thread_id, device_id],
    )?;
    Ok(())
}

fn grants_for_thread(tx: &Transaction<'_>, thread_id: &str) -> Result<Vec<DeviceGrant>> {
    let mut statement = tx.prepare(
        "SELECT thread_id, device_id, agent, granted_at FROM agent_device_grants
         WHERE thread_id = ?1 ORDER BY device_id",
    )?;
    let rows = statement.query_map([thread_id], grant_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn all_grants(tx: &Transaction<'_>) -> Result<Vec<DeviceGrant>> {
    let mut statement = tx.prepare(
        "SELECT thread_id, device_id, agent, granted_at FROM agent_device_grants
         ORDER BY thread_id, device_id",
    )?;
    let rows = statement.query_map([], grant_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// The revoke row names the device and the agent that held it; the thread is in
/// its own column. It never carries a path, command output or a reply.
fn audit_revoke(tx: &Transaction<'_>, actor: &str, grant: &DeviceGrant) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: "device.agent.revoke".into(),
            target: grant.device_id.clone(),
            decision: Some(PolicyEffect::Deny),
            source: "user".into(),
            thread_id: Some(grant.thread_id.clone()),
            run_id: None,
            detail: serde_json::json!({ "agent": grant.agent }),
        },
    )?;
    Ok(())
}
