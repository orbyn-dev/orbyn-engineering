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
//! Compiled first-party plugins are trusted in-process Rust code: they share the daemon's privileges
//! (filesystem, SQLite, credentials, process) and there is no sandbox. The trait boundary limits what
//! the host hands in and prevents accidental coupling, not malicious code; load no untrusted plugins.
//!
//! Panic containment is best-effort for unwinding builds: `Cargo.toml` sets `panic = "abort"` for the
//! shipped release profile, so a release panic in a factory, handler or `Drop` terminates the process.
//! Tests verify `Failed`/`Unavailable` in unwind builds; factories, handlers and `Drop` must stay
//! panic-free, and locks and activation waiters are released before `Drop`.
//!
//! The host consumers (Return Briefing and thread session plan) register into the same API; adding a
//! further first-party read should not modify the generic dispatch, validation or lifecycle code.
//! See `docs/kernel-plugins.md` for the developer guide.

mod access;
mod builder;
mod contract;
mod integrations;
mod lifecycle;
mod registry;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use access::ServiceAccess;
pub(crate) use builder::RegistryBuilder;
#[cfg(test)]
pub(crate) use contract::{AvailabilityState, CallOptions, CancelToken, Outcome, ServiceKey};
pub(crate) use contract::{
    BuildResult, Call, CallCancel, HOST_API, KernelError, KernelPluginDescriptor,
    KernelPluginReport, QueryHandler, ReadQuery, RequestScope, ScopeKind, ScopedReader,
};
#[allow(unused_imports)]
pub(crate) use integrations::{
    IntegrationDescriptor, IntegrationRegistry, KernelIntegrationSelector,
};
pub(crate) use registry::Registry;
