//! Startup SQLite integrity checks, corruption quarantine and restart recovery.
//!
//! `PRAGMA quick_check(1)` runs before any migration. A database that fails is moved
//! aside with its WAL/SHM/journal sidecars to `<db>.corrupt-<unix>` so the original files stay
//! available for manual recovery, and a fresh database opens in its place.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, ErrorCode, TransactionBehavior};

use super::connect;
use crate::error::{CoreError, Result};
use crate::runs::usage_retention::{
    MAX_USAGE_REQUEST_ROWS, prune_usage_requests_startup, retention_cutoff,
};
use crate::util::{now, unix_now};

enum IntegrityProblem {
    Corrupt(String),
    Other(rusqlite::Error),
}

fn inspect(conn: &Connection) -> std::result::Result<(), IntegrityProblem> {
    match conn.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0)) {
        Ok(status) if status.eq_ignore_ascii_case("ok") => Ok(()),
        Ok(status) => Err(IntegrityProblem::Corrupt(status)),
        Err(error) if corruption_error(&error) => Err(IntegrityProblem::Corrupt(error.to_string())),
        Err(error) => Err(IntegrityProblem::Other(error)),
    }
}

fn corruption_error(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(failure, _)
            if matches!(failure.code, ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// Runs `PRAGMA quick_check(1)` and reports its result without changing the database.
pub(crate) fn check_integrity(conn: &Connection) -> Result<()> {
    inspect(conn).map_err(|problem| match problem {
        IntegrityProblem::Corrupt(detail) => {
            CoreError::Internal(format!("SQLite integrity check failed: {detail}"))
        }
        IntegrityProblem::Other(error) => error.into(),
    })
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_owned();
    os.push(suffix);
    PathBuf::from(os)
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Moves the database and its WAL/SHM/journal sidecars aside to the first free
/// `<path>.corrupt-<unix>[-n]` name and returns the quarantined main path.
pub(crate) fn quarantine_database(path: &Path, reason: &str) -> Result<PathBuf> {
    quarantine_database_at(path, reason, unix_now())
}

pub(crate) fn quarantine_database_at(path: &Path, reason: &str, stamp: i64) -> Result<PathBuf> {
    for attempt in 0u64.. {
        let suffix = if attempt == 0 {
            format!(".corrupt-{stamp}")
        } else {
            format!(".corrupt-{stamp}-{attempt}")
        };
        let destination = with_suffix(path, &suffix);
        let sidecars = ["-wal", "-shm", "-journal"];
        if exists(&destination)
            || sidecars
                .iter()
                .any(|s| exists(&with_suffix(&destination, s)))
        {
            continue;
        }
        for sidecar in ["", "-wal", "-shm", "-journal"] {
            let source = with_suffix(path, sidecar);
            if !exists(&source) {
                continue;
            }
            let target = with_suffix(&destination, sidecar);
            std::fs::rename(&source, &target)?;
        }
        tracing::warn!(
            quarantined = %destination.display(),
            reason,
            "corrupt SQLite database quarantined; starting a fresh database"
        );
        return Ok(destination);
    }
    unreachable!("an unbounded suffix search always returns")
}

/// Opens the database connection, checking integrity first. A corrupt database is
/// quarantined and replaced by a fresh one; a fresh database that fails the check is
/// reported instead of quarantined again.
pub(crate) fn open_healthy(path: &Path) -> Result<(Connection, Option<String>)> {
    let first = connect(path)?;
    let quarantined = match inspect(&first) {
        Ok(()) => return Ok((first, None)),
        Err(IntegrityProblem::Other(error)) => return Err(error.into()),
        Err(IntegrityProblem::Corrupt(reason)) => {
            drop(first);
            quarantine_database(path, &reason)?
        }
    };
    let fresh = connect(path)?;
    inspect(&fresh).map_err(|problem| match problem {
        IntegrityProblem::Corrupt(detail) => CoreError::Internal(format!(
            "fresh SQLite database failed its integrity check: {detail}"
        )),
        IntegrityProblem::Other(error) => error.into(),
    })?;
    let name = quarantined
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    Ok((fresh, name))
}

/// Wraps the restart recovery sweeps in one immediate transaction. Each sweep is
/// indexed by migration 144 so startup never scans whole JSON tables.
pub(crate) fn recover_after_restart(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let stamp = now();
    // A firing still `starting` belongs to a service that stopped mid-start.
    tx.execute(
        "UPDATE task_runs SET status = 'interrupted' WHERE status = 'starting'",
        [],
    )?;
    // Synthetic Futures trials own no external processes. Never resume or pass a lost run.
    tx.execute(
        "UPDATE crew_futures_experiments
         SET record = json_set(record, '$.status', 'inconclusive', '$.updatedAt', ?1,
             '$.report', json_object('outcome','inconclusive','reason','Service restarted during replay.'))
         WHERE json_extract(record, '$.status') = 'running'",
        [&stamp],
    )?;
    // Counterexample runs own a browser runner. A lost run is inconclusive, never a pass.
    tx.execute(
        "UPDATE crew_counterexample_runs
         SET record = json_set(record, '$.status', 'inconclusive', '$.error',
             'Service restarted during the run.', '$.updatedAt', ?1, '$.finishedAt', ?1)
         WHERE json_extract(record, '$.status') = 'running'",
        [&stamp],
    )?;
    // A comparison mid-replay has no complete four-version evidence. Never leave it open
    // or treat lost work as a clean result.
    tx.execute(
        "UPDATE crew_counterexample_comparisons
         SET record = json_set(record, '$.state', 'inconclusive', '$.error',
             'Service restarted during the comparison.', '$.updatedAt', ?1)
         WHERE json_extract(record, '$.state') = 'running'",
        [&stamp],
    )?;
    // Unconsumed one-shot computer consent grants must never carry over across a restart.
    tx.execute(
        "DELETE FROM computer_app_grants WHERE decision = 'allow_once'",
        [],
    )?;
    let cutoff = retention_cutoff(&stamp)?;
    prune_usage_requests_startup(&tx, &cutoff, MAX_USAGE_REQUEST_ROWS)?;
    tx.commit()?;
    Ok(())
}
