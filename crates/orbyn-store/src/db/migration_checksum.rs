//! SQL migration checksums: additive `schema_migrations.checksum` tracking.
//!
//! Rows recorded before checksum support keep a NULL checksum and are not checked, so older
//! databases still open. Migrations recorded from now on store the SHA-256 of their SQL
//! (normalized to LF line endings); a later mismatch or unknown checksummed version fails
//! the open immediately instead of running against a drifted schema.

use std::collections::HashMap;
use std::sync::OnceLock;

use rusqlite::Connection;

use crate::error::{CoreError, Result};
use crate::migrations::MIGRATIONS;
use crate::util::sha256_hex;

static EXPECTED_CHECKSUMS: OnceLock<HashMap<i64, String>> = OnceLock::new();

fn expected_checksums() -> &'static HashMap<i64, String> {
    EXPECTED_CHECKSUMS.get_or_init(|| {
        MIGRATIONS
            .iter()
            .map(|(version, sql)| (*version, checksum(sql)))
            .collect()
    })
}

pub(crate) fn checksum(sql: &str) -> String {
    let normalized = sql.replace("\r\n", "\n");
    sha256_hex(normalized.as_bytes())
}

pub(crate) fn has_table(conn: &Connection, table: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get(0),
    )?)
}

pub(crate) fn has_index(conn: &Connection, index: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1)",
        [index],
        |row| row.get(0),
    )?)
}

pub(crate) fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    let mut statement = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Adds the nullable checksum column to an existing ledger. Fresh databases create it
/// directly in the table definition; `ALTER TABLE` keeps older ledgers upgrade-safe.
pub(crate) fn ensure_checksum_column(conn: &Connection) -> Result<()> {
    if has_column(conn, "schema_migrations", "checksum")? {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE schema_migrations ADD COLUMN checksum TEXT")?;
    Ok(())
}

/// Verifies every checksummed ledger row against this build's migration SQL before any
/// migration or recovery runs. Legacy rows with NULL checksums stay unverified.
pub(crate) fn verify_recorded(conn: &Connection) -> Result<()> {
    let expected = expected_checksums();
    let mut statement =
        conn.prepare("SELECT version, checksum FROM schema_migrations WHERE checksum IS NOT NULL")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (version, recorded) = row?;
        let Some(expected) = expected.get(&version) else {
            return Err(CoreError::Internal(format!(
                "Schema migration {version} has a recorded checksum but is not in this build's migration list."
            )));
        };
        if *expected != recorded {
            return Err(CoreError::Internal(format!(
                "Schema migration {version} checksum mismatch: the database recorded {recorded}, but this build's SQL hashes to {expected}. Refusing to open a database whose migration history drifted."
            )));
        }
    }
    Ok(())
}
