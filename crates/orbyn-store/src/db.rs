//! SQLite connection setup, WAL configuration, schema migration, transaction
//! commit with post-commit follower wakeups, and shared row/wire helpers.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use orbyn_contracts::{AgUiEvent, Run, RunState, ThreadEvent};
use rusqlite::{Connection, Row, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::hub::EventHub;
use crate::util::now;
use crate::{Store, crew_escape_retention, migrations, plan_preview_upgrade};

/// Events appended in the current transaction, published after commit.
#[derive(Default)]
pub(crate) struct Appended(pub(crate) Vec<(String, i64)>);

impl Store {
    /// Opens the database and applies migrations. `epoch` identifies this
    /// process as the owner of the runs it admits.
    pub fn open(path: &Path, epoch: impl Into<String>) -> Result<Self> {
        let (write, upgrade) = open_write_db(path)?;
        // A firing still `starting` belongs to a service that stopped mid-start.
        write.execute(
            "UPDATE task_runs SET status = 'interrupted' WHERE status = 'starting'",
            [],
        )?;
        // Synthetic Futures trials own no external processes. Never resume or pass a lost run.
        write.execute(
            "UPDATE crew_futures_experiments
             SET record = json_set(record, '$.status', 'inconclusive', '$.updatedAt', ?1,
                 '$.report', json_object('outcome','inconclusive','reason','Service restarted during replay.'))
             WHERE json_extract(record, '$.status') = 'running'",
            [now()],
        )?;
        // Counterexample runs own a browser runner. A lost run is inconclusive, never a pass.
        write.execute(
            "UPDATE crew_counterexample_runs
             SET record = json_set(record, '$.status', 'inconclusive', '$.error',
                 'Service restarted during the run.', '$.updatedAt', ?1, '$.finishedAt', ?1)
             WHERE json_extract(record, '$.status') = 'running'",
            [now()],
        )?;
        // A comparison mid-replay has no complete four-version evidence. Never leave it open
        // or treat lost work as a clean result.
        write.execute(
            "UPDATE crew_counterexample_comparisons
             SET record = json_set(record, '$.state', 'inconclusive', '$.error',
                 'Service restarted during the comparison.', '$.updatedAt', ?1)
             WHERE json_extract(record, '$.state') = 'running'",
            [now()],
        )?;
        Ok(Self {
            write: Mutex::new(write),
            read: Mutex::new(connect(path)?),
            epoch: epoch.into(),
            hub: EventHub::default(),
            project_changes: tokio::sync::watch::channel(0).0,
            run_changes: tokio::sync::watch::channel(0).0,
            account_changes: tokio::sync::watch::channel(0).0,
            upgrade,
            cancels: Mutex::default(),
        })
    }

    /// Replaces the on-disk SQLite database at `db_path` with a freshly migrated
    /// empty database while keeping this `Store` usable in place.
    pub fn reset_in_place(&self, db_path: &Path) -> Result<()> {
        // Consistent lock order: write then read.
        let mut write = self.writer();
        let mut read = self.reader();
        // Release all OS file handles to the database, WAL and SHM files before
        // unlinking (required on Windows as well as clean on Unix).
        *write = Connection::open_in_memory()?;
        *read = Connection::open_in_memory()?;

        let reopened: Result<(Connection, Connection)> = (|| {
            for suffix in ["", "-wal", "-shm"] {
                let mut os = db_path.as_os_str().to_owned();
                os.push(suffix);
                let target = std::path::PathBuf::from(os);
                match std::fs::remove_file(&target) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            }

            let (fresh_write, _) = open_write_db(db_path)?;
            Ok((fresh_write, connect(db_path)?))
        })();

        match reopened {
            Ok((fresh_write, fresh_read)) => {
                *write = fresh_write;
                *read = fresh_read;
            }
            Err(error) => {
                // Best-effort reopen so the live daemon does not stay wedged on unmigrated `:memory:` handles.
                if db_path.exists()
                    && let (Ok(restored_write), Ok(restored_read)) =
                        (connect(db_path), connect(db_path))
                {
                    *write = restored_write;
                    *read = restored_read;
                }
                return Err(error);
            }
        }
        drop(read);
        drop(write);

        self.cancels
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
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

    pub fn reader(&self) -> MutexGuard<'_, Connection> {
        self.read
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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
        drop(conn);
        for (thread_id, seq) in appended.0 {
            self.hub.committed(&thread_id, seq);
        }
        Ok(value)
    }
}

#[cfg(any(test, feature = "test-support"))]
fn fast_test_sqlite() -> bool {
    std::env::var_os("ORBYN_TEST_FAST_SQLITE").as_deref() != Some(std::ffi::OsStr::new("0"))
}

#[cfg(all(not(any(test, feature = "test-support")), debug_assertions))]
fn fast_test_sqlite() -> bool {
    std::env::var_os("ORBYN_TEST_FAST_SQLITE").as_deref() == Some(std::ffi::OsStr::new("1"))
}

#[cfg(all(not(any(test, feature = "test-support")), not(debug_assertions)))]
const fn fast_test_sqlite() -> bool {
    false
}

fn configure_wal(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    if fast_test_sqlite() {
        conn.pragma_update(None, "synchronous", "OFF")?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
    } else {
        conn.pragma_update(None, "synchronous", "NORMAL")?;
    }
    Ok(())
}

fn open_write_db(path: &Path) -> Result<(Connection, Option<orbyn_contracts::DatabaseUpgrade>)> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut write = connect(path)?;
    refuse_newer(&write)?;
    configure_wal(&write)?;
    let upgrade = migrate(&mut write)?;
    Ok((write, upgrade))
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
    conn.pragma_update(None, "foreign_keys", "ON")?;
    if fast_test_sqlite() {
        conn.pragma_update(None, "temp_store", "MEMORY")?;
    }
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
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

/// Counterexamples first shipped under provisional migration 128, but 128 is claimed by other
/// open stacks too: Next-Gen continuity (`crew_worker_checkpoints`, 128–131) and PR #3501's usage
/// stack (`usage_requests`, 128–130). Counterexamples owns provisional 132. When an existing
/// database recorded our four tables under 128, has no 132 row yet and no known foreign 128
/// table, move that ledger row to 132 before applying migrations: our tables stay (`IF NOT
/// EXISTS`) and the 128 slot can apply another stack later without being skipped. Never delete a
/// 128 row when 132 is already recorded or a foreign owner is present: that would re-run the
/// other stack's non-idempotent migration (for example `CREATE TABLE usage_requests`).
fn reconcile_counterexample_migration(conn: &Connection) -> Result<()> {
    let has = |name: &str| -> Result<bool> {
        Ok(conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [name],
            |row| row.get(0),
        )?)
    };
    if !has("schema_migrations")? || !has("crew_counterexample_scenarios")? {
        return Ok(());
    }
    // Known 128 owners: Next-Gen continuity (`crew_worker_checkpoints`) and the usage stack
    // (`usage_requests`). If either is present, 128 is not ours to move.
    if has("crew_worker_checkpoints")? || has("usage_requests")? {
        return Ok(());
    }
    let legacy: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE version = 128)",
        [],
        |row| row.get(0),
    )?;
    if !legacy {
        return Ok(());
    }
    // Never delete or re-label 128 when 132 is already recorded: the 128 row may belong to a
    // foreign stack that shares this number, and re-applying that migration would fail.
    let already_132: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE version = 132)",
        [],
        |row| row.get(0),
    )?;
    if already_132 {
        return Ok(());
    }
    conn.execute(
        "UPDATE schema_migrations SET version = 132 WHERE version = 128",
        [],
    )?;
    Ok(())
}
/// Applies every missing migration and reports an upgrade of an existing database:
/// the highest version it held before and after. A database with no recorded
/// version, which this start creates, is not an upgrade.
pub(crate) fn migrate(conn: &mut Connection) -> Result<Option<orbyn_contracts::DatabaseUpgrade>> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        )",
    )?;
    reconcile_counterexample_migration(conn)?;
    let version = |conn: &Connection| -> Result<i64> {
        Ok(conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?)
    };
    let before = version(conn)?;
    // Never publish a partial replacement of the preview numbering. Every
    // migration outside this collision window keeps its own transaction.
    for group in migrations::MIGRATIONS.chunk_by(|(left, _), (right, _)| {
        plan_preview_upgrade::WINDOW.contains(left) && plan_preview_upgrade::WINDOW.contains(right)
    }) {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (version, sql) in group {
            if version == plan_preview_upgrade::WINDOW.start() {
                plan_preview_upgrade::align(&tx)?;
            }
            let applied: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE version = ?1)",
                [version],
                |row| row.get(0),
            )?;
            if !applied {
                tx.execute_batch(sql)?;
                tx.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                    params![version, now()],
                )?;
            }
        }
        tx.commit()?;
    }
    let after = version(conn)?;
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
    let seq: i64 = tx.query_row(
        "UPDATE threads SET next_seq = next_seq + 1, updated_at = ?2 WHERE id = ?1
         RETURNING next_seq - 1",
        params![thread_id, now()],
        |row| row.get(0),
    )?;
    let record = ThreadEvent {
        seq,
        thread_id: thread_id.to_owned(),
        run_id: run_id.map(str::to_owned),
        ts: now(),
        event: event.clone(),
    };
    tx.execute(
        "INSERT INTO thread_events (thread_id, seq, run_id, ts, event)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            record.thread_id,
            record.seq,
            record.run_id,
            record.ts,
            serde_json::to_string(event)?
        ],
    )?;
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
fn index_message(
    tx: &Transaction<'_>,
    record: &ThreadEvent,
    message_id: &str,
    role: &str,
    text: &str,
) -> Result<()> {
    tx.execute(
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
    Ok(Run {
        id: row.get("id")?,
        thread_id: row.get("thread_id")?,
        state,
        error: row.get("error")?,
        started_at: row.get("started_at")?,
        ended_at: row.get("ended_at")?,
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
