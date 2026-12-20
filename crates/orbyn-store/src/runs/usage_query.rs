//! Paged and streamed readers for request-level usage rows.
//!
//! Page queries apply replacement and cumulative-snapshot resolution in SQL. Iterators hold
//! one deferred read transaction on a connection outside the fixed read pool, so every page
//! sees one WAL snapshot and nested store reads can still use the pooled readers. They never
//! materialize the whole table; the whole-window `Vec` helpers stay under test support only.

use std::collections::VecDeque;

use rusqlite::{Connection, params};

use super::usage_ledger::{COLUMNS, StoredUsageRequest, row_to_request};
use crate::Store;
use crate::error::Result;

pub(crate) const USAGE_PAGE_SIZE: usize = 256;
const USAGE_PAGE_MAX: usize = 1_000;

fn page_limit(limit: usize) -> i64 {
    limit.clamp(1, USAGE_PAGE_MAX) as i64
}

pub(crate) fn effective_page_sql() -> String {
    // SQLite trim defaults to ASCII space. Match Rust str::trim for the presence
    // check only, preserving exact opaque identifiers for indexed comparisons.
    const SPACE: &str = "char(9,10,11,12,13,32,133,160,5760,8192,8193,8194,8195,8196,8197,8198,8199,8200,8201,8202,8232,8233,8239,8287,12288)";
    // Separate lookups let SQLite seek by run when the session is missing,
    // instead of scanning all sessionless readings for each candidate.
    format!(
        "SELECT {COLUMNS} FROM usage_requests u
         WHERE (?1 IS NULL OR u.day >= ?1)
           AND (?2 IS NULL OR u.id > ?2)
           AND NOT EXISTS (
               SELECT 1 FROM usage_requests r
               WHERE r.semantics = 'replacement'
                 AND r.replaces_key = u.request_key
                 AND (?1 IS NULL OR r.day >= ?1)
           )
           AND (
               u.semantics != 'cumulative'
               OR u.id = CASE
                 WHEN trim(u.session, {SPACE}) != '' THEN (
                   SELECT MAX(c.id) FROM usage_requests c
                   WHERE c.semantics = 'cumulative'
                     AND (?1 IS NULL OR c.day >= ?1)
                     AND c.account = u.account
                     AND c.harness = u.harness
                     AND COALESCE(c.session, '') = COALESCE(u.session, '')
                     AND c.attempt = u.attempt
                     AND c.operation = u.operation
                 )
                 WHEN trim(u.run, {SPACE}) != '' THEN (
                   SELECT MAX(c.id) FROM usage_requests c INDEXED BY usage_requests_by_run
                   WHERE c.run = u.run
                     AND c.semantics = 'cumulative'
                     AND (?1 IS NULL OR c.day >= ?1)
                     AND c.account = u.account
                     AND c.harness = u.harness
                     AND COALESCE(trim(c.session, {SPACE}), '') = ''
                     AND c.attempt = u.attempt
                     AND c.operation = u.operation
                 )
                 ELSE u.id
               END
           )
         ORDER BY u.id ASC LIMIT ?3"
    )
}

fn read_page(
    conn: &Connection,
    since: Option<&str>,
    after_id: Option<i64>,
    limit: usize,
    effective: bool,
) -> Result<Vec<StoredUsageRequest>> {
    let sql = if effective {
        effective_page_sql()
    } else {
        format!(
            "SELECT {COLUMNS} FROM usage_requests
             WHERE (?1 IS NULL OR day >= ?1) AND (?2 IS NULL OR id > ?2)
             ORDER BY id ASC LIMIT ?3"
        )
    };
    let mut statement = conn.prepare(&sql)?;
    let mapped =
        statement.query_map(params![since, after_id, page_limit(limit)], row_to_request)?;
    let mut rows = Vec::new();
    for row in mapped {
        rows.push(row?);
    }
    Ok(rows)
}

impl Store {
    /// One bounded page of stored request rows from `since` onward, oldest first, after `after_id`.
    pub fn usage_requests_page(
        &self,
        since: Option<&str>,
        after_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<StoredUsageRequest>> {
        let conn = self.reader();
        read_page(&conn, since, after_id, limit, false)
    }

    /// One bounded page of effective request rows: replacement corrections supersede the
    /// rows they name and cumulative snapshots keep the latest row per
    /// account, harness, session, attempt and operation. Without a session, group
    /// within a run only. Without either identity, retain each individual row.
    pub fn effective_usage_requests_page(
        &self,
        since: Option<&str>,
        after_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<StoredUsageRequest>> {
        let conn = self.reader();
        read_page(&conn, since, after_id, limit, true)
    }

    /// Streams stored request rows oldest first in bounded pages over one read snapshot.
    pub fn usage_requests_iter(&self, since: Option<&str>) -> UsageRequestsIter<'_> {
        UsageRequestsIter {
            store: self,
            connection: None,
            since: since.map(str::to_owned),
            after_id: None,
            buffer: VecDeque::new(),
            done: false,
            effective: false,
        }
    }

    /// Streams effective request rows oldest first in bounded pages over one read snapshot.
    pub fn effective_usage_requests_iter(&self, since: Option<&str>) -> UsageRequestsIter<'_> {
        UsageRequestsIter {
            store: self,
            connection: None,
            since: since.map(str::to_owned),
            after_id: None,
            buffer: VecDeque::new(),
            done: false,
            effective: true,
        }
    }

    /// Compatibility helper for tests and test support: materializes the whole window.
    #[cfg(any(test, feature = "test-support"))]
    pub fn usage_requests_since(&self, since: Option<&str>) -> Result<Vec<StoredUsageRequest>> {
        self.usage_requests_iter(since).collect()
    }

    /// Compatibility helper for tests and test support: materializes the effective window.
    #[cfg(any(test, feature = "test-support"))]
    pub fn effective_usage_requests(&self, since: Option<&str>) -> Result<Vec<StoredUsageRequest>> {
        self.effective_usage_requests_iter(since).collect()
    }
}

/// Bounded page iterator over stored or effective request rows.
pub struct UsageRequestsIter<'a> {
    store: &'a Store,
    connection: Option<Connection>,
    since: Option<String>,
    after_id: Option<i64>,
    buffer: VecDeque<StoredUsageRequest>,
    done: bool,
    effective: bool,
}

impl UsageRequestsIter<'_> {
    fn page(&mut self) -> Result<Vec<StoredUsageRequest>> {
        if self.connection.is_none() {
            let conn = self.store.read.snapshot_connection()?;
            if let Err(error) = conn.execute_batch("BEGIN DEFERRED") {
                drop(conn);
                self.store.read.release_snapshot();
                return Err(error.into());
            }
            self.connection = Some(conn);
        }
        let conn = self.connection.as_ref().expect("connection opened above");
        read_page(
            conn,
            self.since.as_deref(),
            self.after_id,
            USAGE_PAGE_SIZE,
            self.effective,
        )
    }
}

impl Iterator for UsageRequestsIter<'_> {
    type Item = Result<StoredUsageRequest>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(row) = self.buffer.pop_front() {
                return Some(Ok(row));
            }
            if self.done {
                return None;
            }
            match self.page() {
                Ok(rows) => {
                    if rows.len() < USAGE_PAGE_SIZE {
                        self.done = true;
                    }
                    if let Some(last) = rows.last() {
                        self.after_id = Some(last.id);
                    }
                    self.buffer = rows.into_iter().collect();
                }
                Err(error) => {
                    self.done = true;
                    return Some(Err(error));
                }
            }
        }
    }
}

impl Drop for UsageRequestsIter<'_> {
    fn drop(&mut self) {
        if let Some(conn) = self.connection.take() {
            let _ = conn.execute_batch("ROLLBACK");
            drop(conn);
            self.store.read.release_snapshot();
        }
    }
}
