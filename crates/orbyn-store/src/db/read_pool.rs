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
use crate::error::Result;

/// Maximum concurrent pooled SQLite read connections.
pub(crate) const READ_POOL_SIZE: usize = 4;

pub(crate) fn open_connections(path: &Path, capacity: usize) -> Result<Vec<Connection>> {
    let mut connections = Vec::with_capacity(capacity);
    for _ in 0..capacity {
        connections.push(connect(path)?);
    }
    Ok(connections)
}

struct PoolState {
    idle: Vec<Connection>,
    checked_out: usize,
    resetting: bool,
}

struct SnapshotState {
    active: usize,
    blocking: bool,
}

pub(crate) struct ReadPool {
    #[allow(dead_code)]
    path: PathBuf,
    state: Mutex<PoolState>,
    available: Condvar,
    snapshots: Mutex<SnapshotState>,
    snapshots_changed: Condvar,
}

impl ReadPool {
    pub(crate) fn open(path: &Path, capacity: usize) -> Result<Self> {
        Ok(Self {
            path: path.to_path_buf(),
            state: Mutex::new(PoolState {
                idle: open_connections(path, capacity)?,
                checked_out: 0,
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
    #[allow(dead_code)]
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
        let connection = connect(&self.path);
        if connection.is_err() {
            self.release_snapshot();
        }
        connection
    }

    #[allow(dead_code)]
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
        while state.checked_out > 0 {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn one_connection_pool() -> ReadPool {
        ReadPool {
            path: PathBuf::from(":memory:"),
            state: Mutex::new(PoolState {
                idle: vec![Connection::open_in_memory().unwrap()],
                checked_out: 0,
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
