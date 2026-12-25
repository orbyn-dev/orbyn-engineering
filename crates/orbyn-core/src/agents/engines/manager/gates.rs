use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};

use super::super::{EngineManager, lock, warm};
use crate::error::{CoreError, Result};

/// A warm process being started; updates wait until it is dropped.
pub struct WarmStart(Arc<Mutex<usize>>);

impl Drop for WarmStart {
    fn drop(&mut self) {
        let mut count = lock(&self.0);
        *count = count.saturating_sub(1);
    }
}

/// Exclusion held for one configuration commit.
pub struct ConfigurationGate<'a> {
    _updating: MutexGuard<'a, HashSet<String>>,
    _operations: MutexGuard<'a, HashSet<String>>,
}

/// Dropping the operation releases admission even on cancellation or failure.
pub struct NativeOperation {
    set: Arc<Mutex<HashSet<String>>>,
    id: String,
}

impl Drop for NativeOperation {
    fn drop(&mut self) {
        lock(&self.set).remove(&self.id);
    }
}

impl EngineManager {
    /// Holds off every engine update while a warm process starts, or refuses while
    /// one is running.
    pub fn begin_warm(&self) -> Option<WarmStart> {
        let updating = lock(&self.updating);
        if !updating.is_empty() {
            return None;
        }
        *lock(&self.warming) += 1;
        Some(WarmStart(self.warming.clone()))
    }

    /// True while `thread` has a process waiting for its next turn.
    pub fn has_warm(&self, thread: &str) -> bool {
        lock(&self.warm).contains_key(thread)
    }

    /// Keeps a process for `thread`'s next turn, replacing any earlier one. Refused
    /// while an engine updates, since it would hold the binary being replaced.
    pub fn park_warm(&self, thread: &str, entry: warm::WarmEntry) -> bool {
        let updating = lock(&self.updating);
        if !updating.is_empty() {
            return false;
        }
        lock(&self.warm).insert(thread.to_owned(), entry);
        true
    }

    /// The process kept for `thread`, which is no longer kept either way.
    pub fn take_warm(&self, thread: &str) -> Option<warm::WarmEntry> {
        lock(&self.warm).remove(thread)
    }

    /// Ends `thread`'s warm process if it is still the one named `id`.
    pub fn expire_warm(&self, thread: &str, id: &str) {
        let mut warm = lock(&self.warm);
        if warm.get(thread).is_some_and(|entry| entry.id == id) {
            let entry = warm.remove(thread);
            drop(warm);
            drop(entry);
        }
    }

    /// Ends every idle warm process (on shutdown or when MCP tool exposure changes).
    pub fn end_warm(&self) {
        let warm = std::mem::take(&mut *lock(&self.warm));
        drop(warm);
    }

    /// Instances may share a binary, so no run starts during any engine update.
    pub fn admit_with<T>(&self, engine: &str, admit: impl FnOnce() -> Result<T>) -> Result<T> {
        let updating = lock(&self.updating);
        let operations = lock(&self.native_operations);
        if !updating.is_empty() || operations.contains(engine) {
            return Err(CoreError::EngineBusy(engine.to_owned()));
        }
        admit()
    }

    /// Begins one bounded operation for an effective instance. An active model
    /// turn alone does not block management of other native session IDs.
    pub fn begin_native_operation(&self, engine: &str) -> Result<NativeOperation> {
        let updating = lock(&self.updating);
        let mut operations = lock(&self.native_operations);
        if !updating.is_empty() || !operations.insert(engine.to_owned()) {
            return Err(CoreError::EngineBusy(engine.to_owned()));
        }
        Ok(NativeOperation {
            set: self.native_operations.clone(),
            id: engine.to_owned(),
        })
    }

    /// Holds admission exclusion while provider configuration is committed, so no
    /// command is replaced under a native-session operation or an update. Keep the
    /// gate only across the synchronous commit.
    pub fn configuration_gate(&self) -> Result<ConfigurationGate<'_>> {
        let updating = lock(&self.updating);
        let operations = lock(&self.native_operations);
        if let Some(engine) = operations.iter().next().or_else(|| updating.iter().next()) {
            return Err(CoreError::EngineBusy(engine.clone()));
        }
        Ok(ConfigurationGate {
            _updating: updating,
            _operations: operations,
        })
    }

    /// Runs `change` under the configuration gate.
    pub fn change_provider_configuration<T>(
        &self,
        change: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let _gate = self.configuration_gate()?;
        change()
    }
}
