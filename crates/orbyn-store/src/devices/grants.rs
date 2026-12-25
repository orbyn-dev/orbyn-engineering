//! Thread-scoped agent-device grants (H27). A grant covers one device in one
//! thread only; the primary key is `(thread_id, device_id)`, so it never grows
//! into a wider permission. Archiving or deleting a thread drops its grants.

use orbyn_contracts::PolicyEffect;
use rusqlite::{OptionalExtension, Row, Transaction, params};

use crate::error::Result;
use crate::util::now;
use crate::{AuditRecord, Store, insert_audit};

/// The live device a grant was made for, and who answered. A request compares
/// the platform and name so a removed device's id reused by a new device never
/// inherits the old grant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceGrantFacts {
    pub platform: Option<String>,
    pub name: Option<String>,
    pub by: Option<String>,
    pub mode: Option<String>,
}

/// One stored thread grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceGrant {
    pub thread_id: String,
    pub device_id: String,
    pub agent: String,
    pub platform: Option<String>,
    pub name: Option<String>,
    pub by: Option<String>,
    pub mode: Option<String>,
    pub granted_at: String,
    /// The person has taken the device over: the agent's requests are refused until they hand it back.
    pub paused: bool,
}

fn grant_row(row: &Row<'_>) -> rusqlite::Result<DeviceGrant> {
    Ok(DeviceGrant {
        thread_id: row.get("thread_id")?,
        device_id: row.get("device_id")?,
        agent: row.get("agent")?,
        platform: row.get("platform")?,
        name: row.get("name")?,
        by: row.get("granted_by")?,
        mode: row.get("mode")?,
        granted_at: row.get("granted_at")?,
        paused: row.get::<_, i64>("paused")? != 0,
    })
}

/// Adds or refreshes one thread grant inside a decision's transaction. The
/// decision's own audit row is written by that transaction, so this adds none.
/// With `keep` an existing grant stays exactly as it is, so a request that only
/// reuses it never changes who granted it, in which mode, or when.
pub(crate) fn grant_in(
    tx: &Transaction<'_>,
    thread_id: &str,
    device_id: &str,
    agent: &str,
    facts: &DeviceGrantFacts,
    granted_at: &str,
    keep: bool,
) -> Result<()> {
    let on_conflict = if keep {
        "DO NOTHING"
    } else {
        "DO UPDATE SET
             agent = excluded.agent, platform = excluded.platform, name = excluded.name,
             granted_by = excluded.granted_by, mode = excluded.mode, granted_at = excluded.granted_at,
             paused = 0"
    };
    tx.execute(
        &format!(
            "INSERT INTO agent_device_grants
                 (thread_id, device_id, agent, platform, name, granted_by, mode, granted_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(thread_id, device_id) {on_conflict}"
        ),
        params![
            thread_id,
            device_id,
            agent,
            facts.platform,
            facts.name,
            facts.by,
            facts.mode,
            granted_at
        ],
    )?;
    Ok(())
}

/// Drops every grant of a thread inside the caller's transaction, for archiving
/// and deleting. The thread's own life-cycle audit row covers the change.
pub(crate) fn delete_thread_grants(tx: &Transaction<'_>, thread_id: &str) -> Result<usize> {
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
            "SELECT thread_id, device_id, agent, platform, name, granted_by, mode, granted_at, paused
             FROM agent_device_grants WHERE thread_id = ?1 AND device_id = ?2",
            params![thread_id, device_id],
            grant_row,
        )
        .optional()?)
}

impl Store {
    /// Stores a thread grant. The gate's decision path writes its own audit row
    /// in the same transaction; this entry point is for tests and repair.
    pub fn insert_device_grant(&self, thread_id: &str, device_id: &str, agent: &str) -> Result<()> {
        self.insert_device_grant_with(thread_id, device_id, agent, &DeviceGrantFacts::default())
    }

    /// As [`Self::insert_device_grant`], with the live device facts a request
    /// compares before it lets the grant answer.
    pub fn insert_device_grant_with(
        &self,
        thread_id: &str,
        device_id: &str,
        agent: &str,
        facts: &DeviceGrantFacts,
    ) -> Result<()> {
        self.commit(|tx, _| {
            grant_in(tx, thread_id, device_id, agent, facts, &now(), false)?;
            Ok(())
        })
    }

    /// The grant for this thread and this device, if any.
    pub fn device_grant(&self, thread_id: &str, device_id: &str) -> Result<Option<DeviceGrant>> {
        read_grant(&self.reader(), thread_id, device_id)
    }

    /// Pauses or resumes one grant: the person taking a device over, or handing it back. False when there is no
    /// such grant. Writes one audit row; a repeat of the state it is already in writes none.
    pub fn set_device_grant_paused(
        &self,
        thread_id: &str,
        device_id: &str,
        paused: bool,
        actor: &str,
    ) -> Result<bool> {
        self.commit(|tx, _| {
            let Some(grant) = read_grant(tx, thread_id, device_id)? else {
                return Ok(false);
            };
            if grant.paused != paused {
                tx.execute(
                    "UPDATE agent_device_grants SET paused = ?3 WHERE thread_id = ?1 AND device_id = ?2",
                    params![thread_id, device_id, i64::from(paused)],
                )?;
                insert_audit(
                    tx,
                    &AuditRecord {
                        actor: actor.to_owned(),
                        action: if paused {
                            "device.agent.pause"
                        } else {
                            "device.agent.resume"
                        }
                        .into(),
                        target: grant.device_id.clone(),
                        decision: None,
                        source: "user".into(),
                        thread_id: Some(grant.thread_id.clone()),
                        run_id: None,
                        detail: serde_json::json!({ "agent": grant.agent }),
                    },
                )?;
            }
            Ok(true)
        })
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

    /// Revokes every grant for one device across all threads. Returns how many rows went.
    pub fn revoke_grants_for_device(&self, device_id: &str, actor: &str) -> Result<usize> {
        self.commit(|tx, _| {
            let grants = grants_for_device(tx, device_id)?;
            tx.execute(
                "DELETE FROM agent_device_grants WHERE device_id = ?1",
                [device_id],
            )?;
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

    /// Revokes grants whose device is no longer in the live list, so a removed
    /// device leaves no permission behind and a reused id starts from asking.
    /// Only grants on a platform in `read` are judged: a platform whose read
    /// failed says nothing about its devices. A grant stored without a platform
    /// uses the platform its device id starts with.
    pub fn revoke_absent_device_grants(
        &self,
        live: &[String],
        read: &[&str],
        actor: &str,
    ) -> Result<usize> {
        self.commit(|tx, _| {
            let grants = all_grants(tx)?;
            let absent: Vec<&DeviceGrant> = grants
                .iter()
                .filter(|grant| {
                    let platform = grant
                        .platform
                        .as_deref()
                        .or_else(|| grant.device_id.split_once(':').map(|(head, _)| head));
                    platform.is_some_and(|platform| read.contains(&platform))
                        && !live.contains(&grant.device_id)
                })
                .collect();
            for grant in &absent {
                delete_one(tx, &grant.thread_id, &grant.device_id)?;
                audit_revoke(tx, actor, grant)?;
            }
            Ok(absent.len())
        })
    }

    /// The newest thread grant in one project, or on this computer. The state
    /// read shows one; a thread may hold one per device.
    pub fn latest_device_grant(&self, project_id: Option<&str>) -> Result<Option<DeviceGrant>> {
        let conn = self.reader();
        Ok(conn
            .query_row(
                "SELECT g.thread_id, g.device_id, g.agent, g.platform, g.name, g.granted_by,
                        g.mode, g.granted_at, g.paused
                 FROM agent_device_grants g JOIN threads t ON t.id = g.thread_id
                 WHERE ?1 IS NULL OR t.project_id = ?1
                 ORDER BY g.granted_at DESC, g.rowid DESC LIMIT 1",
                [project_id],
                grant_row,
            )
            .optional()?)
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
        "SELECT thread_id, device_id, agent, platform, name, granted_by, mode, granted_at, paused
         FROM agent_device_grants WHERE thread_id = ?1 ORDER BY device_id",
    )?;
    let rows = statement.query_map([thread_id], grant_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn grants_for_device(tx: &Transaction<'_>, device_id: &str) -> Result<Vec<DeviceGrant>> {
    let mut statement = tx.prepare(
        "SELECT thread_id, device_id, agent, platform, name, granted_by, mode, granted_at, paused
         FROM agent_device_grants WHERE device_id = ?1 ORDER BY thread_id",
    )?;
    let rows = statement.query_map([device_id], grant_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn all_grants(tx: &Transaction<'_>) -> Result<Vec<DeviceGrant>> {
    let mut statement = tx.prepare(
        "SELECT thread_id, device_id, agent, platform, name, granted_by, mode, granted_at, paused
         FROM agent_device_grants ORDER BY thread_id, device_id",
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
