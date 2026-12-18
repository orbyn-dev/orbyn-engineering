//! The compiled Kernel runtime: registrations, typed invocation, availability and observations.
//! Registrations are immutable after build; only lifecycle state and observations change.
//! Activation, cancellation and disposal live in [`super::lifecycle`].

use std::any::Any;
use std::collections::HashMap;
#[cfg(test)]
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};
use std::time::Instant;

use super::access::{InFlight, ServiceAccess, failure_class, refusal_class};
#[cfg(test)]
use super::contract::{Availability, AvailabilityState, KernelPluginReport, Observation};
use super::contract::{
    BuildResult, Call, CallCancel, CallOptions, KernelError, KernelPluginDescriptor,
    KernelPluginKind, Outcome, QueryHandler, ReadQuery, ScopeKind, ScopedReader,
};

#[cfg(test)]
const OBSERVATION_CAPACITY: usize = 64;

pub(super) const CLOSING_BIT: u64 = 1 << 63;
pub(super) const STOPPED_BIT: u64 = 1 << 62;
pub(super) const IN_FLIGHT_MASK: u64 = !(CLOSING_BIT | STOPPED_BIT);

pub(super) type Factory =
    Box<dyn Fn(&ServiceAccess<'_>) -> BuildResult<Arc<dyn Any + Send + Sync>> + Send + Sync>;

pub(super) struct QueryHandlerBox<Q: ReadQuery>(pub(super) Box<dyn QueryHandler<Q>>);

pub(super) enum Lifecycle {
    #[cfg(test)]
    Disabled,
    Registered,
    Starting,
    Ready(Arc<dyn Any + Send + Sync>),
    Failed {
        cause: String,
    },
    Stopped,
}

pub(super) struct PluginRecord {
    pub(super) descriptor: KernelPluginDescriptor,
    pub(super) build: Factory,
    pub(super) kind: KernelPluginKind,
    pub(super) dependencies: Vec<usize>,
    pub(super) state: Mutex<Lifecycle>,
    pub(super) ready: RwLock<Option<Arc<dyn Any + Send + Sync>>>,
}

/// The compiled registry: immutable registrations plus per-plugin lifecycle state.
pub(crate) struct Registry {
    pub(super) records: Vec<PluginRecord>,
    pub(super) capabilities: HashMap<&'static str, usize>,
    pub(super) disposal_order: Vec<usize>,
    #[cfg(test)]
    observations: Mutex<VecDeque<Observation>>,
    pub(super) call_state: AtomicU64,
    pub(super) drain_lock: Mutex<bool>,
    pub(super) drain_cv: Condvar,
    pub(super) condvar: Condvar,
    /// Queued waiters per plugin index, test-visible so tests observe real queuing.
    #[cfg(test)]
    pub(super) waiters: Vec<AtomicUsize>,
}

impl Registry {
    pub(super) fn from_parts(
        records: Vec<PluginRecord>,
        capabilities: HashMap<&'static str, usize>,
        disposal_order: Vec<usize>,
    ) -> Self {
        #[cfg(test)]
        let waiters = (0..records.len()).map(|_| AtomicUsize::new(0)).collect();
        Self {
            records,
            capabilities,
            disposal_order,
            #[cfg(test)]
            observations: Mutex::new(VecDeque::with_capacity(OBSERVATION_CAPACITY)),
            call_state: AtomicU64::new(0),
            drain_lock: Mutex::new(false),
            drain_cv: Condvar::new(),
            condvar: Condvar::new(),
            #[cfg(test)]
            waiters,
        }
    }

    /// A registry with no plugins: every registered read is unavailable and the original paths
    /// serve. Used only when the compiled registrations fail their own build checks, which a test
    /// proves never happens for the shipped set.
    pub(crate) fn empty() -> Self {
        Self {
            records: Vec::new(),
            capabilities: HashMap::new(),
            disposal_order: Vec::new(),
            #[cfg(test)]
            observations: Mutex::new(VecDeque::new()),
            call_state: AtomicU64::new(0),
            drain_lock: Mutex::new(false),
            drain_cv: Condvar::new(),
            condvar: Condvar::new(),
            #[cfg(test)]
            waiters: Vec::new(),
        }
    }

    pub(super) fn is_closing(&self) -> bool {
        (self.call_state.load(Ordering::Acquire) & CLOSING_BIT) != 0
    }

    pub(crate) fn has_in_flight(&self) -> bool {
        (self.call_state.load(Ordering::Acquire) & IN_FLIGHT_MASK) != 0
    }

    pub(super) fn exit_call(&self) {
        let prev = self.call_state.fetch_sub(1, Ordering::AcqRel);
        if (prev & CLOSING_BIT) != 0 && (prev & STOPPED_BIT) == 0 && (prev & IN_FLIGHT_MASK) == 1 {
            let _g = self
                .drain_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            self.drain_cv.notify_all();
        }
    }

    /// Effective availability of a registered plugin, or `None` when the id is unknown.
    #[cfg(test)]
    pub(crate) fn plugin_availability(&self, plugin_id: &str) -> Option<Availability> {
        self.records
            .iter()
            .position(|record| record.descriptor.id == plugin_id)
            .map(|index| self.availability_of(index))
    }

    /// Effective availability of the plugin that provides `Q`. A key provided by a service plugin
    /// or by nothing is `Unavailable`: services never satisfy a read query.
    #[cfg(test)]
    pub(crate) fn read_availability<Q: ReadQuery>(&self) -> Availability {
        match self.capabilities.get(Q::KEY) {
            Some(&index) if self.records[index].kind == KernelPluginKind::Query => {
                self.availability_of(index)
            }
            _ => Availability::unavailable("no plugin provides this read query"),
        }
    }

    /// Every registration with its effective availability, in registration order.
    #[cfg(test)]
    pub(crate) fn plugins(&self) -> Vec<KernelPluginReport> {
        self.records
            .iter()
            .enumerate()
            .map(|(index, record)| KernelPluginReport {
                descriptor: record.descriptor,
                availability: self.availability_of(index),
            })
            .collect()
    }

    /// The most recent observations, oldest first, capped at 64.
    #[cfg(test)]
    pub(crate) fn observations(&self) -> Vec<Observation> {
        self.observations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    /// Number of callers currently waiting on this plugin's shared activation. Test-only.
    #[cfg(test)]
    pub(crate) fn waiters_for_test(&self, plugin_id: &str) -> usize {
        self.records
            .iter()
            .position(|record| record.descriptor.id == plugin_id)
            .map(|index| self.waiters[index].load(Ordering::SeqCst))
            .unwrap_or(0)
    }

    /// Runs a typed read through its registered handler. A handler refusal is returned unchanged
    /// even when shutdown/cancellation races the call; `Unavailable`, `Failed` and `Cancelled` may
    /// fall back to the host's original implementation, which re-checks authority.
    pub(crate) fn invoke<'a, Q: ReadQuery>(
        &'a self,
        reader: Q::Reader<'a>,
        input: Q::Input,
    ) -> std::result::Result<Q::Output, KernelError> {
        self.invoke_with::<Q>(reader, input, CallOptions::default())
    }

    /// Runs a typed read with optional per-request cancellation and deadline.
    pub(crate) fn invoke_with<'a, Q: ReadQuery>(
        &'a self,
        reader: Q::Reader<'a>,
        input: Q::Input,
        options: CallOptions<'a>,
    ) -> std::result::Result<Q::Output, KernelError> {
        let scope = reader.scope();
        let started = (cfg!(test) || tracing::enabled!(tracing::Level::DEBUG)).then(Instant::now);
        let Some(index) = (if self.records.len() <= 8 {
            self.records
                .iter()
                .position(|r| r.descriptor.provides == Q::KEY)
        } else {
            self.capabilities.get(Q::KEY).copied()
        }) else {
            return Err(KernelError::Unavailable {
                plugin: Q::KEY,
                reason: "no plugin provides this read query".into(),
            });
        };
        let record = &self.records[index];
        if record.kind != KernelPluginKind::Query {
            return Err(KernelError::Unavailable {
                plugin: Q::KEY,
                reason: "no plugin provides this read query".into(),
            });
        }
        if record.descriptor.scope != Q::SCOPE || scope.kind() != Q::SCOPE {
            let error = KernelError::Failed {
                plugin: record.descriptor.id,
                cause: "scope mismatch".into(),
            };
            self.observe(record, scope.kind(), started, &error);
            return Err(error);
        }
        let prev = self.call_state.fetch_add(1, Ordering::AcqRel);
        let _in_flight = InFlight::enter(self);
        if (prev & CLOSING_BIT) != 0 {
            return Err(KernelError::Unavailable {
                plugin: record.descriptor.id,
                reason: "the Kernel is shut down".into(),
            });
        }
        let cancel = CallCancel {
            call_state: Some(&self.call_state),
            request: options.cancel,
            deadline: options.deadline,
        };
        if let Some(error) = cancel.check(record.descriptor.id) {
            self.observe(record, scope.kind(), started, &error);
            return Err(error);
        }
        let mut ready = Some(record.ready.read().unwrap_or_else(PoisonError::into_inner));
        let cold;
        let instance = match ready.as_deref().and_then(Option::as_deref) {
            Some(instance) => instance,
            None => {
                ready = None;
                cold = self
                    .activate(index)
                    .inspect_err(|error| self.observe(record, scope.kind(), started, error))?;
                &*cold
            }
        };
        let handler = match instance.downcast_ref::<QueryHandlerBox<Q>>() {
            Some(handler) => handler,
            None => {
                drop(ready);
                let cause = "the registered handler has an unexpected type".to_owned();
                self.fail_ready(record, &cause);
                let error = KernelError::Failed {
                    plugin: record.descriptor.id,
                    cause,
                };
                self.observe(record, scope.kind(), started, &error);
                return Err(error);
            }
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            handler.0.read(Call {
                reader,
                cancel,
                input,
            })
        }));
        drop(ready);
        let failure = match outcome {
            // A refusal is never converted into cancellation: the host must see a denial as a
            // denial and must never retry it through the original implementation.
            Ok(Err(error)) if failure_class(&error).is_none() => {
                let refusal = KernelError::Refused(error);
                self.observe(record, scope.kind(), started, &refusal);
                return Err(refusal);
            }
            _ if cancel.is_explicitly_cancelled() => KernelError::Cancelled {
                plugin: record.descriptor.id,
            },
            _ if cancel.is_timed_out() => KernelError::TimedOut {
                plugin: record.descriptor.id,
            },
            Err(_) => KernelError::Failed {
                plugin: record.descriptor.id,
                cause: "the handler panicked".into(),
            },
            Ok(Ok(value)) => {
                if let Some(started) = started {
                    self.record(record, scope.kind(), started, Outcome::Ok, None);
                }
                return Ok(value);
            }
            Ok(Err(error)) => KernelError::Failed {
                plugin: record.descriptor.id,
                cause: failure_class(&error).unwrap_or("internal").to_owned(),
            },
        };
        self.observe(record, scope.kind(), started, &failure);
        Err(failure)
    }

    fn fail_ready(&self, record: &PluginRecord, cause: &str) {
        let mut state = record
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut replaced = None;
        if matches!(*state, Lifecycle::Ready(_)) {
            let _ = record
                .ready
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            let next = Lifecycle::Failed {
                cause: cause.to_owned(),
            };
            replaced = Some(std::mem::replace(&mut *state, next));
        }
        drop(state);
        self.condvar.notify_all();
        drop(replaced);
    }

    #[cfg(test)]
    fn availability_of(&self, index: usize) -> Availability {
        let record = &self.records[index];
        let state = record
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*state {
            Lifecycle::Disabled => {
                return Availability::new(
                    AvailabilityState::Disabled,
                    Some("the plugin is disabled".into()),
                );
            }
            Lifecycle::Failed { cause } => {
                return Availability::new(AvailabilityState::Failed, Some(cause.clone()));
            }
            Lifecycle::Ready(_) => return Availability::new(AvailabilityState::Ready, None),
            Lifecycle::Stopped => {
                return Availability::new(
                    AvailabilityState::Stopped,
                    Some("the Kernel is shut down".into()),
                );
            }
            Lifecycle::Starting => return Availability::new(AvailabilityState::Starting, None),
            Lifecycle::Registered => {}
        }
        drop(state);
        for &dep in &record.dependencies {
            let dependency = self.availability_of(dep);
            let blocked = match dependency.state {
                AvailabilityState::Disabled => Some("disabled".to_owned()),
                AvailabilityState::Failed => Some(format!(
                    "failed ({})",
                    dependency.reason.unwrap_or_default()
                )),
                AvailabilityState::Blocked => Some(format!(
                    "blocked ({})",
                    dependency.reason.unwrap_or_default()
                )),
                AvailabilityState::Stopped | AvailabilityState::Unavailable => {
                    Some("unavailable".to_owned())
                }
                AvailabilityState::Eligible
                | AvailabilityState::Starting
                | AvailabilityState::Ready => None,
            };
            if let Some(reason) = blocked {
                return Availability::new(
                    AvailabilityState::Blocked,
                    Some(format!(
                        "required plugin `{}`: {reason}",
                        self.records[dep].descriptor.id
                    )),
                );
            }
        }
        Availability::new(AvailabilityState::Eligible, None)
    }

    fn observe(
        &self,
        record: &PluginRecord,
        scope: ScopeKind,
        started: Option<Instant>,
        error: &KernelError,
    ) {
        let Some(started) = started else {
            return;
        };
        let (outcome, cause) = match error {
            KernelError::Unavailable { reason, .. } => (Outcome::Unavailable, Some(reason.clone())),
            KernelError::Failed { cause, .. } => (Outcome::Failed, Some(cause.clone())),
            KernelError::Cancelled { .. } => (Outcome::Cancelled, None),
            KernelError::TimedOut { .. } => (Outcome::TimedOut, None),
            KernelError::Refused(error) => {
                (Outcome::Refused, Some(refusal_class(error).to_owned()))
            }
        };
        self.record(record, scope, started, outcome, cause);
    }

    fn record(
        &self,
        record: &PluginRecord,
        scope: ScopeKind,
        started: Instant,
        outcome: Outcome,
        cause: Option<String>,
    ) {
        let duration_micros = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        #[cfg(test)]
        {
            let mut queue = self
                .observations
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if queue.len() == OBSERVATION_CAPACITY {
                queue.pop_front();
            }
            queue.push_back(Observation {
                plugin_id: record.descriptor.id,
                plugin_version: record.descriptor.version,
                query_key: record.descriptor.provides,
                scope,
                outcome,
                cause: cause.clone(),
            });
        }
        tracing::debug!(
            plugin = record.descriptor.id,
            version = record.descriptor.version,
            query = record.descriptor.provides,
            scope = scope.as_str(),
            duration_micros,
            outcome = outcome.as_str(),
            cause = cause.as_deref().unwrap_or(""),
            "kernel read query"
        );
    }
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("plugins", &self.records.len())
            .field("closed", &self.is_closing())
            .finish()
    }
}
