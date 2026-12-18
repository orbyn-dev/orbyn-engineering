//! Activation, cancellation and reverse-dependency disposal. Lazy single-flight activation runs
//! dependencies and the factory outside the state lock; a panic is caught and mapped to `Failed`
//! so waiters and later calls never wedge in `Starting`.
//!
//! Panic containment is best-effort only where the binary unwinds. The shipped release profile sets
//! `panic = "abort"` (`Cargo.toml`), so a release panic in a factory, handler or `Drop` terminates
//! the process; all three must stay panic-free and locks/waiters drop before `Drop`.

use std::any::Any;
#[cfg(not(test))]
use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

use super::access::{ACTIVE_REGISTRY, ServiceAccess};
use super::contract::KernelError;
use super::registry::{CLOSING_BIT, IN_FLIGHT_MASK, Lifecycle, Registry, STOPPED_BIT};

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

    /// Stops admissions, drains in-flight calls and disposes ready instances in reverse
    /// dependency order. Idempotent. `Drop` calls this too, so dropping the registry disposes
    /// deterministically as well. Waiters are woken before instances drop, so a panicking plugin
    /// `Drop` cannot leave activation waiters asleep.
    pub(crate) fn shutdown(&self) {
        let stopped = || (self.call_state.load(Ordering::Acquire) & STOPPED_BIT) != 0;
        if stopped() {
            return;
        }
        if (self.call_state.fetch_or(CLOSING_BIT, Ordering::SeqCst) & CLOSING_BIT) == 0 {
            for r in &self.records {
                let _s = r.state.lock().unwrap_or_else(PoisonError::into_inner);
            }
            self.condvar.notify_all();
        }
        if ACTIVE_REGISTRY.with(|s| s.get() == std::ptr::from_ref(self) as usize) {
            return;
        }
        let mut d = self
            .drain_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *d || stopped() {
            while !stopped() {
                d = self
                    .drain_cv
                    .wait(d)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            return;
        }
        *d = true;
        while (self.call_state.load(Ordering::Acquire) & IN_FLIGHT_MASK) != 0 {
            d = self
                .drain_cv
                .wait(d)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(d);
        let mut disposed = Vec::new();
        for &index in &self.disposal_order {
            let mut state = self.records[index]
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *self.records[index]
                .ready
                .write()
                .unwrap_or_else(PoisonError::into_inner) = None;
            if let Lifecycle::Ready(instance) = std::mem::replace(&mut *state, Lifecycle::Stopped) {
                disposed.push(instance);
            }
        }
        self.condvar.notify_all();
        struct StopGuard<'a>(&'a Registry);
        impl Drop for StopGuard<'_> {
            fn drop(&mut self) {
                let _g = self
                    .0
                    .drain_lock
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                self.0.call_state.fetch_or(STOPPED_BIT, Ordering::SeqCst);
                self.0.drain_cv.notify_all();
            }
        }
        let _stop_guard = StopGuard(self);
        // Instances drop outside the lifecycle locks, in reverse dependency order.
        drop(disposed);
    }

    pub(super) fn activate(
        &self,
        index: usize,
    ) -> std::result::Result<Arc<dyn Any + Send + Sync>, KernelError> {
        let record = &self.records[index];
        if self.is_closing() {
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
            if self.is_closing() {
                return Err(KernelError::Unavailable {
                    plugin: record.descriptor.id,
                    reason: "the Kernel is shut down".into(),
                });
            }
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
                if self.is_closing() || matches!(*state, Lifecycle::Stopped) {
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
                *record.ready.write().unwrap_or_else(PoisonError::into_inner) =
                    Some(Arc::clone(&instance));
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
                    KernelError::TimedOut { .. } => {
                        format!("required plugin `{dep_id}` timed out")
                    }
                    KernelError::Refused(_) => format!("required plugin `{dep_id}` was refused"),
                };
                return Err(StartError::Dependency(reason));
            }
        }
        let access = ServiceAccess {
            #[cfg(test)]
            registry: self,
            #[cfg(test)]
            requester: index,
            #[cfg(not(test))]
            _marker: PhantomData,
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
