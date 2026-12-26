//! Bounded SQLite read connection pool.
//!
//! Every `Store::reader()` borrows one pooled WAL reader for the duration of a short
//! SQLite read instead of serializing all reads behind one `Mutex<Connection>`. The pool
//! is bounded to `READ_POOL_SIZE` connections; a reader waits only when every pooled
//! connection is in use. `reset_in_place` waits for all checked-out readers, swaps every
//! connection while new readers wait, and reports the old handles dropped before unlink.

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};

use rusqlite::Connection;

use super::connect;
use super::pragmas::{configure_reader, fast_test_sqlite};
use crate::error::Result;

/// Maximum concurrent pooled SQLite read connections.
pub(crate) const READ_POOL_SIZE: usize = 8;
/// Connections opened eagerly on startup; additional readers open lazily up to `READ_POOL_SIZE`.
pub(crate) const INITIAL_READ_POOL_SIZE: usize = 2;

fn open_reader(path: &Path, query_only: bool) -> Result<Connection> {
    let conn = connect(path)?;
    configure_reader(&conn, fast_test_sqlite(), query_only)?;
    Ok(conn)
}

pub(crate) fn open_connections(path: &Path, count: usize) -> Result<Vec<Connection>> {
    let mut connections = Vec::with_capacity(count);
    for _ in 0..count {
        // Pooled readers defer `query_only = ON` until existing `.reader()` write callers migrate to `.writer()`.
        connections.push(open_reader(path, false)?);
    }
    Ok(connections)
}

struct PoolState {
    idle: Vec<Connection>,
    checked_out: usize,
    opening: usize,
    resetting: bool,
}

struct SnapshotState {
    active: usize,
    blocking: bool,
}

pub(crate) struct ReadPool {
    path: PathBuf,
    max_capacity: usize,
    state: Mutex<PoolState>,
    available: Condvar,
    snapshots: Mutex<SnapshotState>,
    snapshots_changed: Condvar,
}

impl ReadPool {
    pub(crate) fn open(path: &Path, capacity: usize) -> Result<Self> {
        let initial = capacity.min(INITIAL_READ_POOL_SIZE);
        Ok(Self {
            path: path.to_path_buf(),
            max_capacity: capacity,
            state: Mutex::new(PoolState {
                idle: open_connections(path, initial)?,
                checked_out: 0,
                opening: 0,
                resetting: false,
            }),
            available: Condvar::new(),
            snapshots: Mutex::new(SnapshotState {
                active: 0,
                blocking: false,
            }),
            snapshots_changed: Condvar::new(),
        })
    }

    fn snapshot_state(&self) -> std::sync::MutexGuard<'_, SnapshotState> {
        self.snapshots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Opens a read connection outside the fixed pool for a multi-page snapshot.
    /// New snapshots wait while `reset_in_place` pauses them. Used by the paged
    /// usage iterators added with the usage query slice.
    pub(crate) fn snapshot_connection(&self) -> Result<Connection> {
        let mut state = self.snapshot_state();
        while state.blocking {
            state = self
                .snapshots_changed
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        state.active += 1;
        drop(state);
        let connection = open_reader(&self.path, true);
        if connection.is_err() {
            self.release_snapshot();
        }
        connection
    }

    pub(crate) fn release_snapshot(&self) {
        let mut state = self.snapshot_state();
        state.active = state.active.saturating_sub(1);
        self.snapshots_changed.notify_all();
    }

    /// Blocks new snapshots and waits for active ones before a reset swaps the files.
    pub(crate) fn pause_snapshots(&self) -> SnapshotPause<'_> {
        let mut state = self.snapshot_state();
        while state.blocking {
            state = self
                .snapshots_changed
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        state.blocking = true;
        while state.active > 0 {
            state = self
                .snapshots_changed
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        SnapshotPause { pool: self }
    }

    pub(crate) fn acquire(&self) -> ReadGuard<'_> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if state.resetting {
                state = self
                    .available
                    .wait(state)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                continue;
            }
            if let Some(connection) = state.idle.pop() {
                state.checked_out += 1;
                return ReadGuard {
                    pool: self,
                    connection: Some(connection),
                };
            }
            if state.checked_out + state.opening < self.max_capacity {
                state.opening += 1;
                drop(state);
                let opened = open_reader(&self.path, false);
                state = self
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                state.opening -= 1;
                match opened {
                    Ok(connection) if !state.resetting => {
                        state.checked_out += 1;
                        return ReadGuard {
                            pool: self,
                            connection: Some(connection),
                        };
                    }
                    Ok(connection) => {
                        drop(connection);
                        self.available.notify_all();
                        continue;
                    }
                    Err(error) => {
                        tracing::debug!(
                            %error,
                            "lazy ReadPool connection open failed; waiting for existing reader"
                        );
                        if state.resetting {
                            self.available.notify_all();
                        }
                        if state.idle.is_empty()
                            && (state.checked_out > 0 || state.opening > 0 || state.resetting)
                        {
                            state = self
                                .available
                                .wait(state)
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                        }
                        continue;
                    }
                }
            }
            state = self
                .available
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    pub(crate) fn release(&self, connection: Connection) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.idle.push(connection);
        state.checked_out -= 1;
        // While a reset waits for checked_out == 0, a single notify_one could wake
        // another waiting reader that sees resetting and sleeps again, losing the
        // only wakeup the reset needs. Wake every waiter so the reset cannot miss it.
        if state.resetting {
            self.available.notify_all();
        } else {
            self.available.notify_one();
        }
    }

    /// Runs `work` with exclusive access to the idle connection list after every
    /// checked-out reader returned. New readers wait until `work` ends.
    pub(crate) fn exclusive<T>(&self, work: impl FnOnce(&mut Vec<Connection>) -> T) -> T {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while state.resetting {
            state = self
                .available
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        state.resetting = true;
        while state.checked_out > 0 || state.opening > 0 {
            state = self
                .available
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&mut state.idle)));
        state.resetting = false;
        self.available.notify_all();
        match result {
            Ok(value) => value,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    #[cfg(test)]
    pub(crate) fn live_count(&self) -> usize {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.idle.len() + state.checked_out
    }
}

pub(crate) struct SnapshotPause<'a> {
    pool: &'a ReadPool,
}

impl Drop for SnapshotPause<'_> {
    fn drop(&mut self) {
        let mut state = self.pool.snapshot_state();
        state.blocking = false;
        self.pool.snapshots_changed.notify_all();
    }
}

/// One borrowed pooled SQLite read connection, returned on drop.
pub struct ReadGuard<'a> {
    pool: &'a ReadPool,
    connection: Option<Connection>,
}

impl Deref for ReadGuard<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.connection.as_ref().expect("guard holds a connection")
    }
}

impl DerefMut for ReadGuard<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        self.connection.as_mut().expect("guard holds a connection")
    }
}

impl Drop for ReadGuard<'_> {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.take() {
            self.pool.release(connection);
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl crate::Store {
    /// Count actual read statements across this fixture's pooled connections.
    pub fn trace_reader_queries_for_test(&self) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use rusqlite::trace::{TraceEvent, TraceEventCodes};

        let calls = Arc::new(AtomicUsize::new(0));
        self.read.exclusive(|readers| {
            for reader in readers {
                let count = Arc::clone(&calls);
                reader
                    .trace_v2(
                        TraceEventCodes::SQLITE_TRACE_STMT,
                        Some(move |event: TraceEvent<'_>| {
                            if let TraceEvent::Stmt(_, sql) = event
                                && (sql.trim_start().starts_with("SELECT")
                                    || sql.trim_start().starts_with("WITH"))
                            {
                                count.fetch_add(1, Ordering::Relaxed);
                            }
                        }),
                    )
                    .unwrap();
            }
        });
        calls
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_connection_pool() -> ReadPool {
        ReadPool {
            path: PathBuf::from(":memory:"),
            max_capacity: 1,
            state: Mutex::new(PoolState {
                idle: vec![Connection::open_in_memory().unwrap()],
                checked_out: 0,
                opening: 0,
                resetting: false,
            }),
            available: Condvar::new(),
            snapshots: Mutex::new(SnapshotState {
                active: 0,
                blocking: false,
            }),
            snapshots_changed: Condvar::new(),
        }
    }

    #[test]
    fn exclusive_clears_resetting_when_work_panics() {
        let pool = one_connection_pool();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pool.exclusive(|_| panic!("boom"));
        }));
        assert!(result.is_err());
        let guard = pool.acquire();
        let one: i64 = guard.query_row("SELECT 1", [], |row| row.get(0)).unwrap();
        assert_eq!(one, 1);
    }
}
