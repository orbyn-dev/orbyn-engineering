//! Per-call plumbing: in-flight cancellation bookkeeping, typed dependency access and the
//! classification of handler errors into fallback-eligible failures or refusals.

use std::sync::Arc;

use crate::error::CoreError;

use super::contract::{BuildResult, KernelError, KernelPluginKind, ServiceKey};
use super::registry::Registry;

/// Removes one in-flight call from the registry on every return path.
pub(super) struct InFlight<'a> {
    pub(super) registry: &'a Registry,
    pub(super) id: u64,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.registry
            .active_calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.id);
    }
}

/// Typed access to the capabilities the requesting plugin declared. A factory can only read a
/// service its descriptor requires; anything else is refused as a build failure, not a panic.
pub(crate) struct ServiceAccess<'a> {
    pub(super) registry: &'a Registry,
    pub(super) requester: usize,
}

impl ServiceAccess<'_> {
    pub(crate) fn required<S: Send + Sync + 'static>(
        &self,
        key: &ServiceKey<S>,
    ) -> BuildResult<Arc<S>> {
        let record = &self.registry.records[self.requester];
        if !record.descriptor.requires.contains(&key.capability) {
            return Err(format!(
                "plugin `{}` did not declare required capability `{}`",
                record.descriptor.id, key.capability
            ));
        }
        let Some(&index) = self.registry.capabilities.get(key.capability) else {
            return Err(format!(
                "required capability `{}` is not provided",
                key.capability
            ));
        };
        let provider = &self.registry.records[index];
        if provider.kind != KernelPluginKind::Service {
            return Err(format!(
                "required capability `{}` is provided by a query plugin, not a service",
                key.capability
            ));
        }
        if provider.descriptor.scope != record.descriptor.scope {
            return Err(format!(
                "required capability `{}` belongs to another scope",
                key.capability
            ));
        }
        let instance = self.registry.activate(index).map_err(|error| match error {
            KernelError::Failed { cause, .. } => {
                format!("required capability `{}` failed: {cause}", key.capability)
            }
            KernelError::Unavailable { reason, .. } => {
                format!(
                    "required capability `{}` is unavailable: {reason}",
                    key.capability
                )
            }
            _ => format!("required capability `{}` could not start", key.capability),
        })?;
        instance.downcast::<S>().map_err(|_| {
            format!(
                "required capability `{}` has an unexpected type",
                key.capability
            )
        })
    }
}

/// Internal failures for which the original implementation may serve the read. Everything else is
/// an authorization or domain refusal and must surface unchanged.
pub(super) fn failure_class(error: &CoreError) -> Option<&'static str> {
    match error {
        CoreError::Internal(_) => Some("internal"),
        CoreError::Store(_) => Some("store"),
        CoreError::Io(_) => Some("io"),
        CoreError::Json(_) => Some("json"),
        CoreError::Unreadable(_) => Some("unreadable"),
        CoreError::StoredDataDamaged(_) => Some("stored_data_damaged"),
        _ => None,
    }
}

/// Short redacted class for an observation of a refusal. Never the error's own sentence.
pub(super) fn refusal_class(error: &CoreError) -> &'static str {
    match error {
        CoreError::FolderUntrusted
        | CoreError::FolderUntrustedInit
        | CoreError::FolderUntrustedFiles => "untrusted",
        CoreError::NotFound(_) => "not_found",
        CoreError::Invalid(_) => "invalid",
        CoreError::Stale(_) => "stale",
        CoreError::PolicyDenied(_) => "policy_denied",
        CoreError::Unsupported(_) => "unsupported",
        _ => "refused",
    }
}
