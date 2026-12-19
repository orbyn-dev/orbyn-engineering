//! Bounded retention for request-level usage rows.
//!
//! Rows older than `USAGE_REQUEST_RETENTION_DAYS` by `created_at` are removed in bounded
//! batches on write, on startup and by `Store::prune_usage_requests`. The newest
//! `MAX_USAGE_REQUEST_ROWS` rows are also kept on startup and prune. Legacy rows have no
//! foreign keys depending on them; parent/replacement links simply point at kept history.

use rusqlite::{Transaction, params};

use crate::Store;
use crate::error::{CoreError, Result};
use crate::util::{format_unix, parse_time};

/// Days a usage request row is retained by `created_at`.
pub const USAGE_REQUEST_RETENTION_DAYS: i64 = 90;
/// Maximum usage request rows kept by startup and explicit pruning.
pub const MAX_USAGE_REQUEST_ROWS: i64 = 50_000;
const PRUNE_BATCH: i64 = 1_000;
const RECORD_PRUNE_LIMIT: i64 = 128;
/// Maximum expired or over-cap rows one startup open may remove.
pub(crate) const STARTUP_PRUNE_LIMIT: i64 = 512;

/// RFC 3339 cutoff before which rows are expired.
pub(crate) fn retention_cutoff(now_ts: &str) -> Result<String> {
    let now_unix = parse_time(now_ts)
        .ok_or_else(|| CoreError::Invalid("usage retention time must be RFC 3339.".into()))?;
    Ok(format_unix(now_unix.saturating_sub(
        USAGE_REQUEST_RETENTION_DAYS * 24 * 60 * 60,
    )))
}

pub(crate) fn prune_expired_batch(tx: &Transaction<'_>, cutoff: &str, limit: i64) -> Result<usize> {
    Ok(tx.execute(
        "DELETE FROM usage_requests WHERE id IN (
            SELECT id FROM usage_requests WHERE created_at < ?1 ORDER BY id ASC LIMIT ?2
        )",
        params![cutoff, limit],
    )?)
}

fn prune_over_cap_batch(tx: &Transaction<'_>, max_rows: i64, limit: i64) -> Result<usize> {
    // Count only up to max_rows + limit + 1 so a large backlog cannot make this scan unbounded.
    let capped = max_rows.saturating_add(limit).saturating_add(1);
    let total: i64 = tx.query_row(
        "SELECT COUNT(*) FROM (SELECT 1 FROM usage_requests LIMIT ?1)",
        [capped],
        |row| row.get(0),
    )?;
    let excess = total.saturating_sub(max_rows);
    if excess <= 0 {
        return Ok(0);
    }
    let take = excess.min(limit);
    Ok(tx.execute(
        "DELETE FROM usage_requests WHERE id IN (
            SELECT id FROM usage_requests ORDER BY id ASC LIMIT ?1
        )",
        [take],
    )?)
}

fn prune_over_cap(tx: &Transaction<'_>, max_rows: i64) -> Result<usize> {
    let mut removed = 0usize;
    loop {
        let deleted = prune_over_cap_batch(tx, max_rows, PRUNE_BATCH)?;
        removed = removed.saturating_add(deleted);
        if deleted < PRUNE_BATCH as usize {
            return Ok(removed);
        }
    }
}

/// Prunes expired rows in bounded batches, then trims rows beyond `max_rows`.
pub(crate) fn prune_usage_requests_tx(
    tx: &Transaction<'_>,
    cutoff: &str,
    max_rows: i64,
) -> Result<usize> {
    let mut removed = 0usize;
    loop {
        let deleted = prune_expired_batch(tx, cutoff, PRUNE_BATCH)?;
        removed = removed.saturating_add(deleted);
        if deleted < PRUNE_BATCH as usize {
            break;
        }
    }
    removed = removed.saturating_add(prune_over_cap(tx, max_rows)?);
    Ok(removed)
}

/// One bounded startup batch: at most `STARTUP_PRUNE_LIMIT` expired rows and at most
/// `STARTUP_PRUNE_LIMIT` over-cap rows, so opening a large legacy ledger cannot hold one
/// immediate transaction for unbounded work.
pub(crate) fn prune_usage_requests_startup(
    tx: &Transaction<'_>,
    cutoff: &str,
    max_rows: i64,
) -> Result<usize> {
    let mut removed = prune_expired_batch(tx, cutoff, STARTUP_PRUNE_LIMIT)?;
    removed = removed.saturating_add(prune_over_cap_batch(tx, max_rows, STARTUP_PRUNE_LIMIT)?);
    Ok(removed)
}

pub(crate) fn prune_expired_on_record(tx: &Transaction<'_>, cutoff: &str) -> Result<usize> {
    prune_expired_batch(tx, cutoff, RECORD_PRUNE_LIMIT)
}

impl Store {
    /// Prunes expired usage request rows and rows beyond the retention cap.
    pub fn prune_usage_requests(&self, now_ts: &str) -> Result<usize> {
        let cutoff = retention_cutoff(now_ts)?;
        self.commit(|tx, _| prune_usage_requests_tx(tx, &cutoff, MAX_USAGE_REQUEST_ROWS))
    }
}
