//! SQLite connection setup, WAL configuration, schema migration, transaction
//! commit with post-commit follower wakeups, and shared row/wire helpers.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use orbyn_contracts::{AgUiEvent, Run, RunState, ThreadEvent};
use rusqlite::{Connection, Row, Transaction, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::hub::EventHub;
use crate::util::now;
use crate::{Store, crew_escape_retention, migrations, plan_preview_upgrade};

pub(crate) mod events_batch;
pub(crate) mod events_raw;
pub(crate) mod integrity;
pub(crate) mod migration_checksum;
pub(crate) mod pragmas;
pub(crate) mod read_pool;
pub(crate) mod revisions;
mod security_review;
pub(crate) mod tool_call_hygiene;
#[cfg(test)]
mod tool_call_hygiene_tests;
#[cfg(test)]
mod write_batch_tests;
pub use read_pool::ReadGuard;
pub use tool_call_hygiene::{
    MAX_TOOL_CALL_RETENTION_DAYS, MIN_TOOL_CALL_RETENTION_DAYS, ToolCallHygieneReport,
};

use read_pool::{INITIAL_READ_POOL_SIZE, READ_POOL_SIZE};

/// Events appended in the current transaction, published after commit.
#[derive(Default)]
pub(crate) struct Appended(pub(crate) Vec<(String, i64)>);

impl Store {
    /// Opens the database and applies migrations. `epoch` identifies this
    /// process as the owner of the runs it admits.
    pub fn open(path: &Path, epoch: impl Into<String>) -> Result<Self> {
        let (mut write, upgrade, quarantined) = open_write_db(path)?;
        integrity::recover_after_restart(&mut write)?;
        Ok(Self {
            write: Mutex::new(write),
            read: read_pool::ReadPool::open(path, READ_POOL_SIZE)?,
            epoch: epoch.into(),
            hub: EventHub::default(),
            project_changes: tokio::sync::watch::channel(0).0,
            run_changes: tokio::sync::watch::channel(0).0,
            account_changes: tokio::sync::watch::channel(0).0,
            upgrade,
            quarantined,
            cancels: Mutex::default(),
            vault_needles: crate::governance::vault::VaultRedactionCache::default(),
            revisions: revisions::WriteRevisions::default(),
            usage_prune_count: AtomicU64::new(0),
        })
    }

    /// Replaces the on-disk SQLite database at `db_path` with a freshly migrated
    /// empty database while keeping this `Store` usable in place.
    pub fn reset_in_place(&self, db_path: &Path) -> Result<()> {
        let _snapshots = self.read.pause_snapshots();
        // Consistent lock order: write, then the read pool's exclusive swap.
        let mut write = self.writer();
        *write = Connection::open_in_memory()?;
        let swapped = self.read.exclusive(|idle| -> Result<()> {
            let old = std::mem::take(idle);
            // Release all OS file handles before unlinking (required on Windows).
            drop(old);
            let reopened = (|| -> Result<(Connection, Vec<Connection>)> {
                for suffix in ["", "-wal", "-shm", "-journal"] {
                    let mut os = db_path.as_os_str().to_owned();
                    os.push(suffix);
                    let target = std::path::PathBuf::from(os);
                    match std::fs::remove_file(&target) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                let (fresh_write, _, _) = open_write_db(db_path)?;
                let fresh_reads = read_pool::open_connections(db_path, INITIAL_READ_POOL_SIZE)?;
                Ok((fresh_write, fresh_reads))
            })();
            match reopened {
                Ok((fresh_write, fresh_reads)) => {
                    *write = fresh_write;
                    *idle = fresh_reads;
                    Ok(())
                }
                Err(error) => {
                    for _ in 0..INITIAL_READ_POOL_SIZE {
                        idle.push(Connection::open_in_memory()?);
                    }
                    Err(error)
                }
            }
        });
        if let Err(error) = swapped {
            // Best-effort reopen so the live daemon does not stay wedged on unmigrated `:memory:` handles.
            if db_path.exists()
                && let Ok(restored_write) = connect(db_path)
                && let Ok(restored_reads) =
                    read_pool::open_connections(db_path, INITIAL_READ_POOL_SIZE)
            {
                let _ = configure_wal(&restored_write);
                *write = restored_write;
                self.read.exclusive(|idle| *idle = restored_reads);
            }
            return Err(error);
        }
        drop(write);

        self.cancels
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        self.vault_needles.replace(Vec::new());
        self.usage_prune_count.store(0, Ordering::Relaxed);
        self.revisions.bump();
        self.project_changes.send_modify(|n| *n += 1);
        self.run_changes.send_modify(|n| *n += 1);
        self.account_changes.send_modify(|n| *n += 1);
        Ok(())
    }

    /// The schema versions this start moved an existing database between, if it did.
    /// A new database is created, not upgraded, so it reports nothing.
    pub fn upgrade(&self) -> Option<orbyn_contracts::DatabaseUpgrade> {
        self.upgrade.clone()
    }

    /// The quarantined file name when this start replaced a corrupt database.
    pub fn quarantined_database(&self) -> Option<&str> {
        self.quarantined.as_deref()
    }

    /// Wakes on any run starting or ending.
    pub fn subscribe_run_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.run_changes.subscribe()
    }

    /// Passes `outcome` on, counting a run start or end when it succeeded.
    pub(crate) fn run_changed<T>(&self, outcome: Result<T>) -> Result<T> {
        if outcome.is_ok() {
            self.run_changes.send_modify(|count| *count += 1);
        }
        outcome
    }

    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    pub fn hub(&self) -> &EventHub {
        &self.hub
    }

    pub(crate) fn writer(&self) -> MutexGuard<'_, Connection> {
        self.write
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn reader(&self) -> ReadGuard<'_> {
        self.read.acquire()
    }

    /// Runs `PRAGMA optimize` on the writer connection best-effort during shutdown.
    pub fn optimize(&self) {
        let conn = match self.write.try_lock() {
            Ok(conn) => conn,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                tracing::debug!("skipping SQLite PRAGMA optimize because writer is busy");
                return;
            }
        };
        pragmas::optimize(&conn);
    }

    /// Runs `work` in an immediate transaction, then wakes followers for any
    /// event it appended. A failed transaction wakes nobody.
    pub(crate) fn commit<T>(
        &self,
        work: impl FnOnce(&Transaction<'_>, &mut Appended) -> Result<T>,
    ) -> Result<T> {
        let mut conn = self.writer();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut appended = Appended::default();
        let value = work(&tx, &mut appended)?;
        tx.commit()?;
        self.revisions.bump();
        drop(conn);
        for (thread_id, seq) in appended.0 {
            self.hub.committed(&thread_id, seq);
        }
        Ok(value)
    }
}

fn configure_wal(conn: &Connection) -> Result<()> {
    pragmas::configure_writer(conn, pragmas::fast_test_sqlite())
}

fn open_write_db(
    path: &Path,
) -> Result<(
    Connection,
    Option<orbyn_contracts::DatabaseUpgrade>,
    Option<String>,
)> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let (mut write, quarantined) = integrity::open_healthy(path)?;
    refuse_newer(&write)?;
    check_crew_history(&write)?;
    configure_wal(&write)?;
    let upgrade = migrate(&mut write)?;
    Ok((write, upgrade, quarantined))
}

fn connect(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.create_scalar_function(
        "orbyn_escape_writer_version",
        0,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8
            | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC
            | rusqlite::functions::FunctionFlags::SQLITE_INNOCUOUS,
        |_| Ok(crew_escape_retention::WRITER_VERSION),
    )?;
    pragmas::apply_common(&conn, pragmas::fast_test_sqlite())?;
    Ok(conn)
}

fn refuse_newer(conn: &Connection) -> Result<()> {
    let has_table: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'schema_migrations')",
        [],
        |row| row.get(0),
    )?;
    if !has_table {
        return Ok(());
    }
    let found: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?;
    let supported = migrations::MIGRATIONS
        .last()
        .map_or(0, |(version, _)| *version);
    if found > supported {
        return Err(CoreError::DatabaseTooNew { found, supported });
    }
    Ok(())
}

// The usage and Crew previews both recorded 128–131. A number alone cannot
// establish which SQL ran. Reject an incompatible ledger before enabling WAL,
// then recheck under the writer lock before applying any of this window.
// The only movable row is a complete legacy Counterexamples-only 128.
fn check_crew_history(conn: &Connection) -> Result<bool> {
    let tables: std::collections::HashSet<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN (
                'schema_migrations','usage_requests','crew_counterexample_scenarios',
                'crew_counterexample_runs','crew_counterexample_findings',
                'crew_counterexample_comparisons','crew_worker_checkpoints',
                'crew_provider_holds','crew_fallback_policies','crew_always_on_observations',
                'crew_runner_leases','crew_role_grants','crew_role_workspaces',
                'crew_reality_runs','crew_reality_candidates','crew_routine_chains',
                'crew_routine_receipts','crew_feature_health')",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let has = |name: &str| tables.contains(name);
    if !has("schema_migrations") {
        return Ok(false);
    }
    let mut versions = [false; 6];
    let mut stmt =
        conn.prepare("SELECT version FROM schema_migrations WHERE version BETWEEN 128 AND 133")?;
    for row in stmt.query_map([], |row| row.get::<_, i64>(0))? {
        let v = row?;
        if (128..=133).contains(&v) {
            versions[(v - 128) as usize] = true;
        }
    }
    let recorded = |version: i64| versions[(version - 128) as usize];
    let legacy = recorded(128)
        && !has("usage_requests")
        && !has("crew_worker_checkpoints")
        && !recorded(129)
        && !recorded(130)
        && !recorded(131)
        && !recorded(132)
        && !recorded(133)
        && has("crew_counterexample_scenarios")
        && has("crew_counterexample_runs")
        && has("crew_counterexample_findings")
        && has("crew_counterexample_comparisons");
    if recorded(133) && (!recorded(130) || !recorded(132)) {
        return Err(CoreError::Internal(
            "Crew migration 133 requires migrations 130 and 132.".into(),
        ));
    }
    for (version, table) in [
        (128, "crew_worker_checkpoints"),
        (128, "crew_provider_holds"),
        (128, "crew_fallback_policies"),
        (129, "crew_always_on_observations"),
        (129, "crew_runner_leases"),
        (129, "crew_role_grants"),
        (129, "crew_role_workspaces"),
        (130, "crew_reality_runs"),
        (130, "crew_reality_candidates"),
        (131, "crew_routine_chains"),
        (131, "crew_routine_receipts"),
        (131, "crew_feature_health"),
    ] {
        if has(table) != (recorded(version) && !legacy) {
            return Err(CoreError::Internal(format!(
                "Incompatible Crew migration {version}. Open this database with its original build."
            )));
        }
    }
    Ok(legacy)
}

/// Applies every missing migration and reports an upgrade of an existing database:
/// the highest version it held before and after. A database with no recorded
/// version, which this start creates, is not an upgrade.
pub(crate) fn migrate(conn: &mut Connection) -> Result<Option<orbyn_contracts::DatabaseUpgrade>> {
    if !migration_checksum::has_table(conn, "schema_migrations")? {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL,
                checksum TEXT
            )",
        )?;
    }
    if migration_checksum::has_column(conn, "schema_migrations", "checksum")? {
        migration_checksum::verify_recorded(conn)?;
    }
    let latest = migrations::MIGRATIONS.last().map_or(0, |(v, _)| *v);
    let user_version = pragmas::user_version(conn)?;
    let (before, recorded_count) = pragmas::migration_stats(conn)?;
    if user_version == latest
        && before == latest
        && recorded_count == migrations::MIGRATIONS.len() as i64
    {
        return Ok(None);
    }
    check_crew_history(conn)?;
    // Each collision window is atomic. In particular, roll back a legacy
    // 128 relabel if any of the Crew or Counterexamples migrations fail.
    let crew_window = 128..=133;
    for group in migrations::MIGRATIONS.chunk_by(|(left, _), (right, _)| {
        (plan_preview_upgrade::WINDOW.contains(left)
            && plan_preview_upgrade::WINDOW.contains(right))
            || (crew_window.contains(left) && crew_window.contains(right))
    }) {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (version, sql) in group {
            if version == crew_window.start() && check_crew_history(&tx)? {
                tx.execute(
                    "UPDATE schema_migrations SET version = 132 WHERE version = 128",
                    [],
                )?;
            }
            if version == plan_preview_upgrade::WINDOW.start() {
                plan_preview_upgrade::align(&tx)?;
            }
            let applied: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE version = ?1)",
                [version],
                |row| row.get(0),
            )?;
            if !applied {
                // Shipped migrations 139, 151, 152, 153, 155, 156, 157, 158, 159, and 162 use non-idempotent DDL
                // (ALTER TABLE ADD COLUMN or CREATE TABLE without IF NOT EXISTS) whose checksums
                // are immutable. A repair/rewind path can replay them over an already-migrated
                // schema; keep the existing schema objects and data and only record the migration.
                let already_applied = match *version {
                    139 => {
                        migration_checksum::has_column(&tx, "crew_direct_messages", "attachments")?
                    }
                    151 => {
                        migration_checksum::has_column(
                            &tx,
                            "crew_reality_candidates",
                            "offline_compatible_measured",
                        )? && migration_checksum::has_column(
                            &tx,
                            "crew_reality_candidates",
                            "accessibility_passed_measured",
                        )?
                    }
                    152 => {
                        migration_checksum::has_table(&tx, "crew_feature_repair_proposals")?
                            && migration_checksum::has_index(
                                &tx,
                                "crew_feature_repair_proposals_by_project",
                            )?
                    }
                    153 => {
                        migration_checksum::has_table(&tx, "crew_decision_task_seen")?
                            && migration_checksum::has_index(
                                &tx,
                                "crew_decision_task_seen_by_version",
                            )?
                    }
                    155 => {
                        migration_checksum::has_column(&tx, "scheduled_tasks", "target_checkout")?
                    }
                    156 => {
                        migration_checksum::has_column(&tx, "queued_messages", "scheduled")?
                            && migration_checksum::has_column(&tx, "runs", "queued_destination")?
                    }
                    157 => {
                        migration_checksum::has_column(
                            &tx,
                            "scheduled_tasks",
                            "prerequisite_state",
                        )? && migration_checksum::has_column(&tx, "task_runs", "next_run_at")?
                    }
                    158 => {
                        migration_checksum::has_table(&tx, "forge_identity_rules")?
                            && migration_checksum::has_index(
                                &tx,
                                "forge_identity_rules_by_provider_host",
                            )?
                    }
                    159 => {
                        migration_checksum::has_column(&tx, "crew_workflows", "version")?
                            && migration_checksum::has_column(&tx, "crew_workflows", "revision")?
                    }
                    162 => {
                        migration_checksum::has_column(&tx, "runs", "chief_comms_mode")?
                            && migration_checksum::has_column(&tx, "runs", "chief_silent_handoff")?
                    }
                    _ => false,
                };
                if !already_applied {
                    tx.execute_batch(sql)?;
                }
                migration_checksum::ensure_checksum_column(&tx)?;
                tx.execute(
                    "INSERT INTO schema_migrations (version, applied_at, checksum) VALUES (?1, ?2, ?3)",
                    params![version, now(), migration_checksum::checksum(sql)],
                )?;
            }
        }
        tx.commit()?;
    }
    let (after, _) = pragmas::migration_stats(conn)?;
    if after == latest && user_version != latest {
        pragmas::set_user_version(conn, after)?;
    }
    Ok(
        (before > 0 && after > before).then_some(orbyn_contracts::DatabaseUpgrade {
            from: before,
            to: after,
        }),
    )
}

pub(crate) fn insert_event(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    thread_id: &str,
    run_id: Option<&str>,
    event: &AgUiEvent,
) -> Result<ThreadEvent> {
    let ts = now();
    let seq: i64 = tx
        .prepare_cached("UPDATE threads SET next_seq = next_seq + 1, updated_at = ?2 WHERE id = ?1 RETURNING next_seq - 1")?
        .query_row(params![thread_id, ts], |row| row.get(0))?;
    let record = ThreadEvent {
        seq,
        thread_id: thread_id.to_owned(),
        run_id: run_id.map(str::to_owned),
        ts,
        event: event.clone(),
    };
    tx.prepare_cached(events_batch::INSERT_EVENT_SQL)?
        .execute(params![
            record.thread_id,
            record.seq,
            record.run_id,
            record.ts,
            serde_json::to_string(event)?
        ])?;
    match event {
        AgUiEvent::TextMessageStart { message_id, role } => {
            index_message(tx, &record, message_id, role, "")?;
        }
        AgUiEvent::TextMessageContent { message_id, delta } => {
            index_message(tx, &record, message_id, "assistant", delta)?;
        }
        _ => {}
    }
    appended.0.push((thread_id.to_owned(), seq));
    Ok(record)
}

/// Keeps the whole text of a message beside the log, for search.
pub(crate) fn index_message(
    tx: &Transaction<'_>,
    record: &ThreadEvent,
    message_id: &str,
    role: &str,
    text: &str,
) -> Result<()> {
    events_batch::exec_cached(
        tx,
        "INSERT INTO thread_messages (thread_id, run_key, message_id, seq, role, ts, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (thread_id, run_key, message_id)
         DO UPDATE SET text = text || excluded.text",
        params![
            record.thread_id,
            record.run_id.as_deref().unwrap_or(""),
            message_id,
            record.seq,
            role,
            record.ts,
            text
        ],
    )?;
    Ok(())
}

/// The serde name of a unit enum, which is also its stored form.
pub(crate) fn wire_name<T: Serialize>(value: T) -> Result<String> {
    match serde_json::to_value(value)? {
        Value::String(name) => Ok(name),
        other => Err(CoreError::Internal(format!("not a unit enum: {other}"))),
    }
}

pub(crate) fn parse_wire<T: DeserializeOwned>(index: usize, text: String) -> rusqlite::Result<T> {
    serde_json::from_value(Value::String(text)).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

pub(crate) fn parse_json<T: DeserializeOwned>(index: usize, text: &str) -> rusqlite::Result<T> {
    serde_json::from_str(text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

pub(crate) fn run_row(row: &Row<'_>) -> rusqlite::Result<Run> {
    let state: RunState = parse_wire(2, row.get("state")?)?;
    let chief_comms_mode = row
        .get::<_, Option<String>>("chief_comms_mode")?
        .map(|raw| parse_wire(6, raw))
        .transpose()?;
    let chief_silent_handoff: i64 = row.get("chief_silent_handoff")?;
    Ok(Run {
        id: row.get("id")?,
        thread_id: row.get("thread_id")?,
        state,
        error: row.get("error")?,
        started_at: row.get("started_at")?,
        ended_at: row.get("ended_at")?,
        chief_comms_mode,
        chief_silent_handoff: chief_silent_handoff != 0,
    })
}

pub(crate) fn event_row(row: &Row<'_>) -> rusqlite::Result<ThreadEvent> {
    let text: String = row.get("event")?;
    Ok(ThreadEvent {
        seq: row.get("seq")?,
        thread_id: row.get("thread_id")?,
        run_id: row.get("run_id")?,
        ts: row.get("ts")?,
        event: parse_json(4, &text)?,
    })
}
