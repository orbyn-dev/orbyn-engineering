//! SQLite connection and WAL PRAGMA configuration and maintenance helpers.

use std::ffi::OsStr;
use std::time::Duration;

use rusqlite::Connection;

use crate::error::Result;

const DEFAULT_MMAP_BYTES: i64 = 256 * 1024 * 1024;
const MAX_MMAP_MB: i64 = 4_096;
const JOURNAL_SIZE_LIMIT_BYTES: i64 = 64 * 1024 * 1024;
const WAL_AUTOCHECKPOINT_PAGES: i64 = 1_000;

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn fast_test_sqlite() -> bool {
    std::env::var_os("ORBYN_TEST_FAST_SQLITE").as_deref() != Some(OsStr::new("0"))
}

#[cfg(all(not(any(test, feature = "test-support")), debug_assertions))]
pub(crate) fn fast_test_sqlite() -> bool {
    std::env::var_os("ORBYN_TEST_FAST_SQLITE").as_deref() == Some(OsStr::new("1"))
}

#[cfg(all(not(any(test, feature = "test-support")), not(debug_assertions)))]
pub(crate) const fn fast_test_sqlite() -> bool {
    false
}

fn configured_mmap_bytes() -> i64 {
    match std::env::var("ORBYN_SQLITE_MMAP_MB") {
        Ok(raw) => match raw.trim().parse::<i64>() {
            Ok(mb) if mb <= 0 => 0,
            Ok(mb) => mb.min(MAX_MMAP_MB) * 1024 * 1024,
            Err(_) => DEFAULT_MMAP_BYTES,
        },
        Err(_) => DEFAULT_MMAP_BYTES,
    }
}

pub(crate) fn apply_common(conn: &Connection, fast_test: bool) -> Result<()> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    if !fast_test {
        let mmap_bytes = configured_mmap_bytes();
        if let Err(error) = conn.pragma_update(None, "mmap_size", mmap_bytes) {
            tracing::debug!(%error, mmap_bytes, "could not configure SQLite mmap_size");
        }
    }
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(())
}

pub(crate) fn configure_writer(conn: &Connection, fast_test: bool) -> Result<()> {
    conn.pragma_update(None, "cache_size", if fast_test { -2_048 } else { -65_536 })?;
    let journal_mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    if !journal_mode.eq_ignore_ascii_case("wal") {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    conn.pragma_update(
        None,
        "synchronous",
        if fast_test { "OFF" } else { "NORMAL" },
    )?;
    conn.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT_BYTES)?;
    conn.pragma_update(None, "wal_autocheckpoint", WAL_AUTOCHECKPOINT_PAGES)?;
    Ok(())
}

pub(crate) fn configure_reader(conn: &Connection, fast_test: bool, query_only: bool) -> Result<()> {
    if query_only {
        conn.pragma_update(None, "query_only", "ON")?;
    }
    conn.pragma_update(None, "cache_size", if fast_test { -2_048 } else { -32_768 })?;
    Ok(())
}

pub(crate) fn user_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

pub(crate) fn set_user_version(conn: &Connection, version: i64) -> Result<()> {
    conn.pragma_update(None, "user_version", version)?;
    Ok(())
}

pub(crate) fn optimize(conn: &Connection) {
    if let Err(error) = conn.execute_batch("PRAGMA optimize") {
        tracing::debug!(%error, "SQLite PRAGMA optimize failed");
    }
}

pub(crate) fn migration_stats(conn: &Connection) -> Result<(i64, i64)> {
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(version), 0), COUNT(*) FROM schema_migrations",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}
