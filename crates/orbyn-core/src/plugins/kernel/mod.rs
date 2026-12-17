//! Orbyn Kernel pilot: a compiled, in-process plugin boundary for read queries.
//!
//! The Kernel is a logical boundary inside `orbyn-core`, not a second runtime and not a dynamic
//! loader. First-party plugins are compiled into the application, declare stable identities,
//! contract versions, scopes and required capabilities, and are activated lazily on the first
//! request for their capability. A read query receives only a host-issued scope, a narrow reader
//! for its own records, a cancellation token and its minimal input; it never receives `Core`, a
//! store handle or a write method. The host keeps authentication, authorization, project trust,
//! persistence and effects; registration never grants permission.
//!
//! The public surface here is crate-internal: the composition root registers the built-in
//! plugins, feature modules own their typed queries and narrow readers, and routes keep calling the
//! existing `Core` methods.
//!
//! The host consumers that import these contracts (the registered Return Briefing and thread-plan
//! plugins) land in the stacked slices; until then the foundation keeps its own target
//! warning-free.
#![allow(dead_code, unused_imports)]

mod access;
mod builder;
mod contract;
mod lifecycle;
mod registry;

#[cfg(test)]
mod tests;

pub(crate) use access::ServiceAccess;
pub(crate) use builder::RegistryBuilder;
pub(crate) use contract::{
    Availability, AvailabilityState, BuildResult, Call, CancelToken, HOST_API, KernelError,
    Observation, Outcome, PluginDescriptor, PluginReport, QueryHandler, ReadQuery, RequestScope,
    ScopeKind, ServiceKey,
};
pub(crate) use registry::Registry;
