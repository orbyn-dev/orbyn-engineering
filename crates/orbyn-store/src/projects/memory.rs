//! Persistent memory entries at rest (migration 113): project-scoped and personal
//! lessons remembered across sessions, pending agent suggestions and 10-second Undo
//! soft-deletes. Every write records an audit row first in the same transaction.

use orbyn_contracts::{MemoryEntry, MemoryScope, MemoryStatus};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde_json::{Value, json};

use crate::error::{CoreError, Result};
use crate::threads::search::{can_use_trigram, fts_trigram_phrase};
use crate::util::{new_id, now, parse_time, unix_now};
use crate::{AuditRecord, Store, insert_audit};

/// Seconds a forgotten memory stays restorable via Undo.
pub const MEMORY_UNDO_SECS: i64 = 10;
/// Reserved `saved_by` marker for reviewable project rule proposals stored in `memories`.
pub const RULE_PROPOSAL_SAVED_BY: &str = "crew-rule-proposal";

pub(super) const COLUMNS: &str = "id, title, lesson, why, scope, project_id, saved_by, status, created_at, updated_at, checked_at";
const LIST_MEMORIES_FTS_SQL: &str = "SELECT m.id, m.title, m.lesson, m.why, m.scope, m.project_id, m.saved_by, m.status, m.created_at, m.updated_at, m.checked_at
    FROM memories_fts
    JOIN memories m ON m.rowid = memories_fts.rowid
    WHERE memories_fts MATCH ?4
      AND m.deleted_at IS NULL
      AND LOWER(m.saved_by) != LOWER(?5)
      AND (?1 IS NULL OR m.scope = ?1)
      AND (?2 IS NULL OR m.project_id = ?2)
      AND (?3 IS NULL OR LOWER(m.saved_by) = LOWER(?3))
    ORDER BY m.updated_at DESC, m.created_at DESC, m.id DESC";
const LIST_MEMORIES_LIKE_SQL: &str = "SELECT id, title, lesson, why, scope, project_id, saved_by, status, created_at, updated_at, checked_at
    FROM memories
    WHERE deleted_at IS NULL
      AND LOWER(saved_by) != LOWER(?5)
      AND (?1 IS NULL OR scope = ?1)
      AND (?2 IS NULL OR project_id = ?2)
      AND (?3 IS NULL OR LOWER(saved_by) = LOWER(?3))
      AND (?4 IS NULL OR LOWER(title) LIKE ?4 ESCAPE '\\'
           OR LOWER(lesson) LIKE ?4 ESCAPE '\\'
           OR LOWER(why) LIKE ?4 ESCAPE '\\')
    ORDER BY updated_at DESC, created_at DESC, id DESC";

/// Query filters for `Store::list_memories`.
#[derive(Clone, Debug, Default)]
pub struct MemoryFilter {
    pub scope: Option<MemoryScope>,
    pub project_id: Option<String>,
    pub saved_by: Option<String>,
    pub q: Option<String>,
}

/// Fields for creating a memory row in the store (already validated).
#[derive(Clone, Debug)]
pub struct NewMemory {
    pub title: String,
    pub lesson: String,
    pub why: String,
    pub scope: MemoryScope,
    pub project_id: Option<String>,
    pub saved_by: String,
    pub status: MemoryStatus,
}

pub(super) fn scope_str(scope: MemoryScope) -> &'static str {
    match scope {
        MemoryScope::Project => "project",
        MemoryScope::Personal => "personal",
    }
}

pub(super) fn status_str(status: MemoryStatus) -> &'static str {
    match status {
        MemoryStatus::Pending => "pending",
        MemoryStatus::Approved => "approved",
        MemoryStatus::Stale => "stale",
    }
}

fn parse_scope(value: &str) -> rusqlite::Result<MemoryScope> {
    match value {
        "project" => Ok(MemoryScope::Project),
        "personal" => Ok(MemoryScope::Personal),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("unknown memory scope: {other}").into(),
        )),
    }
}

fn parse_status(value: &str) -> rusqlite::Result<MemoryStatus> {
    match value {
        "pending" => Ok(MemoryStatus::Pending),
        "approved" => Ok(MemoryStatus::Approved),
        "stale" => Ok(MemoryStatus::Stale),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("unknown memory status: {other}").into(),
        )),
    }
}

pub(super) fn memory_row(row: &Row<'_>) -> rusqlite::Result<MemoryEntry> {
    let scope_raw: String = row.get("scope")?;
    let status_raw: String = row.get("status")?;
    Ok(MemoryEntry {
        id: row.get("id")?,
        title: row.get("title")?,
        lesson: row.get("lesson")?,
        why: row.get("why")?,
        scope: parse_scope(&scope_raw)?,
        project_id: row.get("project_id")?,
        saved_by: row.get("saved_by")?,
        status: parse_status(&status_raw)?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        checked_at: row.get("checked_at")?,
    })
}

pub(super) fn audit(tx: &Transaction<'_>, action: &str, target: &str, detail: Value) -> Result<()> {
    insert_audit(
        tx,
        &AuditRecord {
            actor: "user".into(),
            action: action.to_owned(),
            target: target.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail,
        },
    )?;
    Ok(())
}

fn memory_missing() -> CoreError {
    CoreError::NotFound("memory".into())
}

fn escape_like(needle: &str) -> String {
    let mut out = String::with_capacity(needle.len() + 4);
    for ch in needle.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    format!("%{out}%")
}

pub(super) fn purge_expired(tx: &Transaction<'_>) -> Result<()> {
    let cutoff = unix_now() - MEMORY_UNDO_SECS;
    let deleted: Vec<(String, String, Option<String>, String)> = {
        let mut stmt = tx.prepare(
            "SELECT id, scope, project_id, deleted_at FROM memories WHERE deleted_at IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, scope, project_id, deleted_at) in deleted {
        let expired = parse_time(&deleted_at).is_none_or(|ts| ts < cutoff);
        if !expired {
            continue;
        }
        audit(
            tx,
            "memory.purge",
            &id,
            json!({ "scope": scope, "project_id": project_id }),
        )?;
        tx.execute("DELETE FROM memories WHERE id = ?1", [&id])?;
    }
    Ok(())
}

fn read_live(tx: &Transaction<'_>, id: &str) -> Result<MemoryEntry> {
    tx.query_row(
        &format!(
            "SELECT {COLUMNS} FROM memories
             WHERE id = ?1 AND deleted_at IS NULL AND LOWER(saved_by) != LOWER(?2)"
        ),
        params![id, RULE_PROPOSAL_SAVED_BY],
        memory_row,
    )
    .optional()?
    .ok_or_else(memory_missing)
}

impl Store {
    /// Lists live memories matching `filter`, plus `(pending_count, total_count)` across all live memories.
    pub fn list_memories(&self, filter: &MemoryFilter) -> Result<(Vec<MemoryEntry>, u32, u32)> {
        let reader = self.reader();
        let scope = filter.scope.map(scope_str);
        let project_id = filter.project_id.as_deref();
        let saved_by = filter.saved_by.as_deref();
        let q_lower = filter
            .q
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(str::to_lowercase);

        let mut entries = if let Some(needle) = q_lower.as_deref().filter(|q| can_use_trigram(q)) {
            let match_expr = fts_trigram_phrase(needle);
            let mut stmt = reader.prepare_cached(LIST_MEMORIES_FTS_SQL)?;
            stmt.query_map(
                params![
                    scope,
                    project_id,
                    saved_by,
                    match_expr,
                    RULE_PROPOSAL_SAVED_BY
                ],
                memory_row,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            // SQLite `LOWER()` folds ASCII only; non-ASCII queries filter in Rust below.
            let q_pattern = q_lower.as_deref().filter(|q| q.is_ascii()).map(escape_like);
            let mut stmt = reader.prepare_cached(LIST_MEMORIES_LIKE_SQL)?;
            stmt.query_map(
                params![
                    scope,
                    project_id,
                    saved_by,
                    q_pattern,
                    RULE_PROPOSAL_SAVED_BY
                ],
                memory_row,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        if let Some(needle) = q_lower.as_deref() {
            entries.retain(|entry| {
                entry.title.to_lowercase().contains(needle)
                    || entry.lesson.to_lowercase().contains(needle)
                    || entry.why.to_lowercase().contains(needle)
            });
        }

        let (pending, total): (i64, i64) = reader.query_row(
            "SELECT
                COALESCE(SUM(CASE WHEN status = 'pending' THEN 1 ELSE 0 END), 0),
                COUNT(*)
             FROM memories
             WHERE deleted_at IS NULL
               AND LOWER(saved_by) != LOWER(?1)",
            [RULE_PROPOSAL_SAVED_BY],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;

        Ok((
            entries,
            u32::try_from(pending).unwrap_or(u32::MAX),
            u32::try_from(total).unwrap_or(u32::MAX),
        ))
    }

    /// Reads one live memory entry by id (excluding reserved project rule proposal rows).
    pub fn get_memory(&self, id: &str) -> Result<MemoryEntry> {
        self.reader()
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM memories
                     WHERE id = ?1 AND deleted_at IS NULL AND LOWER(saved_by) != LOWER(?2)"
                ),
                params![id, RULE_PROPOSAL_SAVED_BY],
                memory_row,
            )
            .optional()?
            .ok_or_else(memory_missing)
    }

    /// Inserts a new memory entry and records its audit row.
    pub fn create_memory(&self, new: NewMemory) -> Result<MemoryEntry> {
        let id = new_id();
        let stamp = now();
        let scope = scope_str(new.scope);
        let status = status_str(new.status);
        self.commit(|tx, _| {
            purge_expired(tx)?;
            audit(
                tx,
                "memory.created",
                &id,
                json!({
                    "scope": scope,
                    "project_id": new.project_id,
                    "status": status,
                }),
            )?;
            tx.execute(
                "INSERT INTO memories (id, title, lesson, why, scope, project_id, saved_by, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![
                    id,
                    new.title,
                    new.lesson,
                    new.why,
                    scope,
                    new.project_id,
                    new.saved_by,
                    status,
                    stamp,
                ],
            )?;
            read_live(tx, &id)
        })
    }

    /// Updates editable text fields (`title`, `lesson`, `why`) on a live memory entry.
    pub fn update_memory(
        &self,
        id: &str,
        title: Option<&str>,
        lesson: Option<&str>,
        why: Option<&str>,
    ) -> Result<MemoryEntry> {
        let stamp = now();
        self.commit(|tx, _| {
            purge_expired(tx)?;
            let current = read_live(tx, id)?;
            let next_title = title.unwrap_or(&current.title);
            let next_lesson = lesson.unwrap_or(&current.lesson);
            let next_why = why.unwrap_or(&current.why);
            audit(
                tx,
                "memory.updated",
                id,
                json!({ "scope": scope_str(current.scope), "project_id": current.project_id }),
            )?;
            tx.execute(
                "UPDATE memories SET title = ?2, lesson = ?3, why = ?4, updated_at = ?5
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![id, next_title, next_lesson, next_why, stamp],
            )?;
            read_live(tx, id)
        })
    }

    /// Transitions a `pending` memory to `approved`. Idempotent when already `approved`.
    pub fn approve_memory(&self, id: &str) -> Result<MemoryEntry> {
        let stamp = now();
        self.commit(|tx, _| {
            purge_expired(tx)?;
            let current = read_live(tx, id)?;
            if current.status == MemoryStatus::Approved {
                return Ok(current);
            }
            audit(
                tx,
                "memory.approved",
                id,
                json!({ "scope": scope_str(current.scope), "project_id": current.project_id }),
            )?;
            tx.execute(
                "UPDATE memories SET status = 'approved', updated_at = ?2
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![id, stamp],
            )?;
            read_live(tx, id)
        })
    }

    /// Soft-deletes a live memory by setting `deleted_at` so a 10-second Undo can restore it.
    pub fn forget_memory(&self, id: &str) -> Result<MemoryEntry> {
        let stamp = now();
        self.commit(|tx, _| {
            purge_expired(tx)?;
            let current = read_live(tx, id)?;
            audit(
                tx,
                "memory.forgotten",
                id,
                json!({ "scope": scope_str(current.scope), "project_id": current.project_id }),
            )?;
            tx.execute(
                "UPDATE memories SET deleted_at = ?2, updated_at = ?2
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![id, stamp],
            )?;
            Ok(current)
        })
    }

    /// Clears `deleted_at` within the 10-second Undo window. Returns `NotFound` when no row
    /// exists, and `Gone` when the row is not soft-deleted or its Undo window has expired.
    pub fn restore_memory(&self, id: &str) -> Result<MemoryEntry> {
        let stamp = now();
        self.commit(|tx, _| {
            let row: Option<(Option<String>, String, Option<String>)> = tx
                .query_row(
                    "SELECT deleted_at, scope, project_id FROM memories
                     WHERE id = ?1 AND LOWER(saved_by) != LOWER(?2)",
                    params![id, RULE_PROPOSAL_SAVED_BY],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            let Some((deleted_at, scope, project_id)) = row else {
                return Err(memory_missing());
            };
            let Some(deleted_stamp) = deleted_at else {
                return Err(CoreError::Gone("This memory is not deleted.".into()));
            };
            let expired = parse_time(&deleted_stamp)
                .is_none_or(|deleted| unix_now().saturating_sub(deleted) > MEMORY_UNDO_SECS);
            if expired {
                audit(
                    tx,
                    "memory.purge",
                    id,
                    json!({ "scope": scope, "project_id": project_id }),
                )?;
                tx.execute("DELETE FROM memories WHERE id = ?1", [id])?;
                return Err(CoreError::Gone(
                    "The undo window for this memory has expired.".into(),
                ));
            }
            audit(
                tx,
                "memory.restored",
                id,
                json!({ "scope": scope, "project_id": project_id }),
            )?;
            tx.execute(
                "UPDATE memories SET deleted_at = NULL, updated_at = ?2 WHERE id = ?1",
                params![id, stamp],
            )?;
            read_live(tx, id)
        })
    }

    /// Hard-deletes a pending suggestion (or soft-deletes if already approved/stale).
    pub fn discard_memory(&self, id: &str) -> Result<()> {
        let stamp = now();
        self.commit(|tx, _| {
            purge_expired(tx)?;
            let current = read_live(tx, id)?;
            if current.status == MemoryStatus::Pending {
                audit(
                    tx,
                    "memory.discarded",
                    id,
                    json!({ "scope": scope_str(current.scope), "project_id": current.project_id }),
                )?;
                tx.execute("DELETE FROM memories WHERE id = ?1", [id])?;
            } else {
                audit(
                    tx,
                    "memory.forgotten",
                    id,
                    json!({ "scope": scope_str(current.scope), "project_id": current.project_id }),
                )?;
                tx.execute(
                    "UPDATE memories SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1",
                    params![id, stamp],
                )?;
            }
            Ok(())
        })
    }
}
