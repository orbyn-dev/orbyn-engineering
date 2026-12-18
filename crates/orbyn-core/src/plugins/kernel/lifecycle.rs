//! Activation, cancellation and reverse-dependency disposal. Lazy single-flight activation runs
//! dependencies and the factory outside the state lock; a panic is caught and mapped to `Failed`
//! so waiters and later calls never wedge in `Starting`.
//!
//! Panic containment is best-effort only where the binary unwinds. The shipped release profile sets
//! `panic = "abort"` (`Cargo.toml`), so a release plugin panic terminates the process; handlers and
//! factories must stay panic-free. The `Failed`/`Unavailable` mapping is verified in debug/test builds.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::access::ServiceAccess;
use super::contract::KernelError;
use super::registry::{Lifecycle, Registry};

const CAUSE_LIMIT: usize = 160;

/// Bounds a build or dependency cause before it enters state, availability, observations or logs.
pub(super) fn bounded_cause(cause: &str) -> String {
    if cause.chars().count() <= CAUSE_LIMIT {
        return cause.to_owned();
    }
    let mut bounded: String = cause.chars().take(CAUSE_LIMIT - 1).collect();
    bounded.push('…');
    bounded
}

enum StartError {
    Dependency(String),
    Build(String),
}

impl Registry {
    /// Resets a plugin whose activation or construction failed so the next call may retry it.
    /// There is no automatic retry on repeated calls; the caller decides when to retry. Returns
    /// whether the plugin was failed and is now registered again.
    #[cfg(test)]
    pub(crate) fn retry(&self, plugin_id: &str) -> bool {
        let Some(index) = self
            .records
            .iter()
            .position(|record| record.descriptor.id == plugin_id)
        else {
            return false;
        };
        let mut state = self.records[index]
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(*state, Lifecycle::Failed { .. }) {
            *state = Lifecycle::Registered;
            true
        } else {
            false
        }
    }

    /// Stops admissions, cancels in-flight calls and disposes ready instances in reverse
    /// dependency order. Idempotent. `Drop` calls this too, so dropping the registry disposes
    /// deterministically as well. Waiters are woken before instances drop, so a panicking plugin
    /// `Drop` cannot leave activation waiters asleep.
    pub(crate) fn shutdown(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        {
            let calls = self
                .active_calls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for token in calls.values() {
                token.cancel();
            }
        }
        let mut disposed = Vec::new();
        for &index in &self.disposal_order {
            let mut state = self.records[index]
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Lifecycle::Ready(instance) = std::mem::replace(&mut *state, Lifecycle::Stopped) {
                disposed.push(instance);
            }
        }
        self.condvar.notify_all();
        // Instances drop outside the lifecycle locks, in reverse dependency order.
        drop(disposed);
    }

    pub(super) fn activate(
        &self,
        index: usize,
    ) -> std::result::Result<Arc<dyn Any + Send + Sync>, KernelError> {
        let record = &self.records[index];
        if self.closed.load(Ordering::SeqCst) {
            return Err(KernelError::Unavailable {
                plugin: record.descriptor.id,
                reason: "the Kernel is shut down".into(),
            });
        }
        let mut state = record
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            match &*state {
                #[cfg(test)]
                Lifecycle::Disabled => {
                    return Err(KernelError::Unavailable {
                        plugin: record.descriptor.id,
                        reason: "the plugin is disabled".into(),
                    });
                }
                Lifecycle::Registered => {
                    *state = Lifecycle::Starting;
                    break;
                }
                Lifecycle::Starting => {
                    #[cfg(test)]
                    self.waiters[index].fetch_add(1, Ordering::SeqCst);
                    state = self
                        .condvar
                        .wait(state)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    #[cfg(test)]
                    self.waiters[index].fetch_sub(1, Ordering::SeqCst);
                }
                Lifecycle::Ready(instance) => return Ok(instance.clone()),
                Lifecycle::Failed { cause } => {
                    return Err(KernelError::Failed {
                        plugin: record.descriptor.id,
                        cause: cause.clone(),
                    });
                }
                Lifecycle::Stopped => {
                    return Err(KernelError::Unavailable {
                        plugin: record.descriptor.id,
                        reason: "the Kernel is shut down".into(),
                    });
                }
            }
        }
        drop(state);
        // A panic anywhere in dependency activation or the factory must fail this plugin and wake
        // every waiter; otherwise `Starting` would be permanent and callers would wait forever.
        match catch_unwind(AssertUnwindSafe(|| self.start(index))) {
            Ok(Ok(instance)) => {
                let mut state = record
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if self.closed.load(Ordering::SeqCst) || matches!(*state, Lifecycle::Stopped) {
                    // The Kernel shut down while this plugin was starting. Drop whatever it built;
                    // never publish an instance after shutdown.
                    *state = Lifecycle::Stopped;
                    drop(state);
                    drop(instance);
                    self.condvar.notify_all();
                    return Err(KernelError::Unavailable {
                        plugin: record.descriptor.id,
                        reason: "the Kernel is shut down".into(),
                    });
                }
                *state = Lifecycle::Ready(instance.clone());
                drop(state);
                self.condvar.notify_all();
                Ok(instance)
            }
            Ok(Err(StartError::Dependency(reason))) => {
                let reason = bounded_cause(&reason);
                let mut state = record
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                // A blocked dependency lets a later call try again once the dependency recovers.
                if matches!(*state, Lifecycle::Starting) {
                    *state = Lifecycle::Registered;
                }
                drop(state);
                self.condvar.notify_all();
                Err(KernelError::Unavailable {
                    plugin: record.descriptor.id,
                    reason,
                })
            }
            Ok(Err(StartError::Build(cause))) => {
                let cause = bounded_cause(&cause);
                let mut state = record
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if matches!(*state, Lifecycle::Starting) {
                    *state = Lifecycle::Failed {
                        cause: cause.clone(),
                    };
                }
                drop(state);
                self.condvar.notify_all();
                Err(KernelError::Failed {
                    plugin: record.descriptor.id,
                    cause,
                })
            }
            Err(_panic) => {
                let cause = "the plugin activation panicked".to_owned();
                let mut state = record
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !matches!(*state, Lifecycle::Stopped) {
                    *state = Lifecycle::Failed {
                        cause: cause.clone(),
                    };
                }
                drop(state);
                self.condvar.notify_all();
                Err(KernelError::Failed {
                    plugin: record.descriptor.id,
                    cause,
                })
            }
        }
    }

    fn start(&self, index: usize) -> Result<Arc<dyn Any + Send + Sync>, StartError> {
        let record = &self.records[index];
        for &dep in &record.dependencies {
            if let Err(error) = self.activate(dep) {
                let dep_id = self.records[dep].descriptor.id;
                let reason = match error {
                    KernelError::Failed { cause, .. } => {
                        format!("required plugin `{dep_id}` failed: {cause}")
                    }
                    KernelError::Unavailable { reason, .. } => {
                        format!("required plugin `{dep_id}` is unavailable: {reason}")
                    }
                    KernelError::Cancelled { .. } => {
                        format!("required plugin `{dep_id}` was cancelled")
                    }
                    KernelError::Refused(_) => format!("required plugin `{dep_id}` was refused"),
                };
                return Err(StartError::Dependency(reason));
            }
        }
        let access = ServiceAccess {
            registry: self,
            requester: index,
        };
        match (record.build)(&access) {
            Ok(instance) => Ok(instance),
            Err(cause) => Err(StartError::Build(cause)),
        }
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        self.shutdown();
    }
}
