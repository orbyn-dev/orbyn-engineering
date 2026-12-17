//! The compiled Kernel registry: validated registrations and effective availability.
//!
//! Registration and dependency resolution happen in [`super::builder::RegistryBuilder::build`].
//! Nothing here activates a plugin or runs a factory; activation, invocation, cancellation and
//! disposal arrive in the stacked runtime slice.

use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::access::ServiceAccess;
use super::contract::{
    Availability, AvailabilityState, BuildResult, PluginDescriptor, PluginKind, PluginReport,
    QueryHandler, ReadQuery,
};

pub(super) type Factory =
    Box<dyn Fn(&ServiceAccess<'_>) -> BuildResult<Arc<dyn Any + Send + Sync>> + Send + Sync>;

/// Wrapper that lets a typed query handler live in an `Arc<dyn Any>` instance slot.
pub(super) struct QueryHandlerBox<Q: ReadQuery>(pub(super) Box<dyn QueryHandler<Q>>);

pub(super) enum Lifecycle {
    Disabled,
    Registered,
}

pub(super) struct PluginRecord {
    pub(super) descriptor: PluginDescriptor,
    pub(super) build: Factory,
    pub(super) kind: PluginKind,
    pub(super) dependencies: Vec<usize>,
    pub(super) state: Mutex<Lifecycle>,
}

/// The compiled registry. Cheap to hold inside `Core`; registrations are immutable after build.
pub(crate) struct Registry {
    pub(super) records: Vec<PluginRecord>,
    pub(super) capabilities: HashMap<&'static str, usize>,
    disposal_order: Vec<usize>,
}

impl Registry {
    pub(super) fn from_parts(
        records: Vec<PluginRecord>,
        capabilities: HashMap<&'static str, usize>,
        disposal_order: Vec<usize>,
    ) -> Self {
        Self {
            records,
            capabilities,
            disposal_order,
        }
    }

    /// Effective availability of a registered plugin, or `None` when the id is unknown.
    pub(crate) fn plugin_availability(&self, plugin_id: &str) -> Option<Availability> {
        self.records
            .iter()
            .position(|record| record.descriptor.id == plugin_id)
            .map(|index| self.availability_of(index))
    }

    /// Effective availability of the plugin that provides `Q`. A key provided by a service plugin
    /// or by nothing is `Unavailable`: services never satisfy a read query.
    pub(crate) fn read_availability<Q: ReadQuery>(&self) -> Availability {
        match self.capabilities.get(Q::KEY) {
            Some(&index) if self.records[index].kind == PluginKind::Query => {
                self.availability_of(index)
            }
            _ => Availability::unavailable("no plugin provides this read query"),
        }
    }

    /// Every registration with its effective availability, in registration order.
    pub(crate) fn plugins(&self) -> Vec<PluginReport> {
        self.records
            .iter()
            .enumerate()
            .map(|(index, record)| PluginReport {
                descriptor: record.descriptor,
                availability: self.availability_of(index),
            })
            .collect()
    }

    fn availability_of(&self, index: usize) -> Availability {
        let record = &self.records[index];
        let state = record
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let disabled = matches!(*state, Lifecycle::Disabled);
        drop(state);
        if disabled {
            return Availability::new(
                AvailabilityState::Disabled,
                Some("the plugin is disabled".into()),
            );
        }
        for &dep in &record.dependencies {
            let dependency = self.availability_of(dep);
            if !dependency.may_serve() {
                let reason = match dependency.state {
                    AvailabilityState::Disabled => "disabled",
                    AvailabilityState::Blocked => "blocked",
                    _ => "unavailable",
                };
                return Availability::new(
                    AvailabilityState::Blocked,
                    Some(format!(
                        "required plugin `{}` is {reason}",
                        self.records[dep].descriptor.id
                    )),
                );
            }
        }
        Availability::new(AvailabilityState::Eligible, None)
    }
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("plugins", &self.records.len())
            .finish()
    }
}
