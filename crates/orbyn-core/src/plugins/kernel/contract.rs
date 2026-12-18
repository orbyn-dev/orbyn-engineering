//! Contracts shared by compiled Kernel plugins and the host.
//!
//! The Kernel is a compiled, in-process boundary: plugins are first-party Rust code registered at
//! build time, never loaded from disk or the network. A plugin declares one stable capability, its
//! required capabilities and its scope. Read queries are typed: the host supplies a scope it has
//! already authorized, a narrow reader that can only reach the feature's own records, a cancellation
//! token and the smallest input the handler needs. A plugin never receives `Core`, a store handle or
//! any write method.

#[cfg(test)]
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use crate::error::{CoreError, Result};

use super::registry::CLOSING_BIT;

/// Host API version supported by this build. A plugin registering for another version is refused.
pub(crate) const HOST_API: u32 = 1;

/// The scope a plugin belongs to. The host issues a matching [`RequestScope`] only after the
/// route's own authority checks; the identifier is never proof of authority by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ScopeKind {
    Project,
    Thread,
    Device,
}

impl ScopeKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Thread => "thread",
            Self::Device => "device",
        }
    }
}

/// Describes one compiled plugin: stable identity, contract version, host API, scope and the
/// capabilities it provides and requires. Every registration provides exactly one capability.
#[derive(Clone, Copy, Debug)]
pub(crate) struct KernelPluginDescriptor {
    /// Stable dotted identifier, e.g. `orbyn.crew.return-briefing`.
    pub(crate) id: &'static str,
    /// Contract version of this plugin, `major.minor.patch`.
    pub(crate) version: &'static str,
    /// The host API this plugin was compiled against; must equal [`HOST_API`].
    pub(crate) host_api: u32,
    pub(crate) scope: ScopeKind,
    /// The one stable capability (query key or service key) this plugin provides.
    pub(crate) provides: &'static str,
    /// Capabilities that must be ready before this plugin may start. A blocked dependency never
    /// starts the dependent.
    pub(crate) requires: &'static [&'static str],
    /// Stable client view id contributed by this plugin, when it contributes one.
    pub(crate) client_view: Option<&'static str>,
}

/// A scope issued by the host for one call after the route's own authority checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RequestScope<'a> {
    kind: ScopeKind,
    id: &'a str,
}

impl<'a> RequestScope<'a> {
    /// A project the caller has already resolved and authorized (project trust, Crew Preview).
    pub(crate) fn project(id: &'a str) -> Result<Self> {
        validate_scope_id(id)?;
        Ok(Self {
            kind: ScopeKind::Project,
            id,
        })
    }

    /// A thread the caller has already resolved through the route's own lookup.
    pub(crate) fn thread(id: &'a str) -> Result<Self> {
        validate_scope_id(id)?;
        Ok(Self {
            kind: ScopeKind::Thread,
            id,
        })
    }

    /// A device-wide read scope issued after the route's own authority checks.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const fn device() -> Self {
        Self {
            kind: ScopeKind::Device,
            id: "device",
        }
    }

    pub(crate) fn kind(&self) -> ScopeKind {
        self.kind
    }

    pub(crate) fn id(&self) -> &'a str {
        self.id
    }
}

fn validate_scope_id(id: &str) -> Result<()> {
    if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        return Err(CoreError::Invalid(
            "The read scope identifier is not valid.".into(),
        ));
    }
    Ok(())
}

/// A narrow, host-issued reader bound to its validated [`RequestScope`].
pub(crate) trait ScopedReader<'a>: Send + Sync {
    fn scope(&self) -> RequestScope<'a>;
}

impl<'a> ScopedReader<'a> for RequestScope<'a> {
    fn scope(&self) -> RequestScope<'a> {
        *self
    }
}

/// A cancellation flag for one in-flight call or plugin lifetime. The host cancels it on
/// shutdown/disposal; handlers may check it between reads and stop early.
#[derive(Clone, Debug, Default)]
pub(crate) struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// Optional per-call cancellation and deadline.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CallOptions<'a> {
    pub(crate) cancel: Option<&'a CancelToken>,
    pub(crate) deadline: Option<Instant>,
}

/// Borrowed, `Copy` cancellation/deadline view with zero allocation.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CallCancel<'a> {
    pub(super) call_state: Option<&'a AtomicU64>,
    pub(super) request: Option<&'a CancelToken>,
    pub(super) deadline: Option<Instant>,
}

impl<'a> CallCancel<'a> {
    #[cfg(test)]
    pub(crate) fn from_token(token: &'a CancelToken) -> Self {
        Self {
            call_state: None,
            request: Some(token),
            deadline: None,
        }
    }

    pub(super) fn check(&self, plugin: &'static str) -> Option<KernelError> {
        if self.is_explicitly_cancelled() {
            Some(KernelError::Cancelled { plugin })
        } else if self.is_timed_out() {
            Some(KernelError::TimedOut { plugin })
        } else {
            None
        }
    }

    pub(super) fn is_explicitly_cancelled(&self) -> bool {
        self.call_state
            .is_some_and(|s| (s.load(Ordering::Acquire) & CLOSING_BIT) != 0)
            || self.request.is_some_and(CancelToken::is_cancelled)
    }

    pub(crate) fn is_timed_out(&self) -> bool {
        self.deadline.is_some_and(|d| Instant::now() >= d)
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.is_explicitly_cancelled() || self.is_timed_out()
    }
}

/// Whether a compiled plugin handles read queries or provides a service other plugins require.
/// The two capability kinds never satisfy each other's dependencies or calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KernelPluginKind {
    Query,
    #[cfg(test)]
    Service,
}

/// A typed read query: a stable key, its scope, its minimal input and its narrow reader.
pub(crate) trait ReadQuery: 'static {
    /// Stable contract key, e.g. `crew.briefing.read.v1`.
    const KEY: &'static str;
    /// The scope the host must issue for this query.
    const SCOPE: ScopeKind;
    type Input: Send + 'static;
    type Output: Send + 'static;
    /// The narrow, host-issued reader this query may use. A query cannot reach another
    /// feature's reader or the store.
    type Reader<'a>: ScopedReader<'a>;
}

/// One call as a handler sees it: scoped narrow reader, cancellation token and input.
pub(crate) struct Call<'a, Q: ReadQuery> {
    pub(crate) reader: Q::Reader<'a>,
    pub(crate) cancel: CallCancel<'a>,
    pub(crate) input: Q::Input,
}

/// The typed implementation registered for one [`ReadQuery`].
pub(crate) trait QueryHandler<Q: ReadQuery>: Send + Sync + 'static {
    fn read(&self, call: Call<'_, Q>) -> Result<Q::Output>;
}

/// Typed key for a capability one plugin supplies to another. The capability name is part of the
/// plugin's declared dependencies, so a factory can only read what its descriptor requires.
#[cfg(test)]
pub(crate) struct ServiceKey<T: Send + Sync + 'static> {
    pub(crate) capability: &'static str,
    marker: PhantomData<fn() -> T>,
}

#[cfg(test)]
impl<T: Send + Sync + 'static> ServiceKey<T> {
    pub(crate) const fn new(capability: &'static str) -> Self {
        Self {
            capability,
            marker: PhantomData,
        }
    }
}

/// Result of a plugin factory: the instance or a short compiled cause (never a secret or payload).
pub(crate) type BuildResult<T> = std::result::Result<T, String>;

/// Why a typed call did not return data. Every variant except `Refused` allows the caller to serve
/// the request through its original implementation; a refusal must surface unchanged and is never
/// retried through another path, even when shutdown, cancellation or a deadline races the call.
#[derive(Debug)]
pub(crate) enum KernelError {
    /// The registered implementation cannot serve this call (not registered, disabled, a required
    /// dependency is blocked, or the Kernel is shut down).
    Unavailable {
        plugin: &'static str,
        reason: String,
    },
    /// Activation or the handler failed internally; `cause` is a redacted class or a bounded
    /// build/activation reason, never a payload.
    Failed { plugin: &'static str, cause: String },
    /// The call was cancelled or its plugin disposed before the result was delivered; any value
    /// the handler produced is discarded.
    Cancelled { plugin: &'static str },
    /// The call exceeded its deadline before completing; any value the handler produced is discarded.
    TimedOut { plugin: &'static str },
    /// An authorization or domain refusal returned by the handler; surface it unchanged.
    Refused(CoreError),
}

impl KernelError {
    /// Whether the caller may fall back to its original implementation. A refusal is never
    /// retried through another path.
    pub(crate) fn may_fall_back(&self) -> bool {
        !matches!(self, Self::Refused(_))
    }

    /// The plugin this failure belongs to.
    pub(crate) fn plugin(&self) -> &'static str {
        match self {
            Self::Unavailable { plugin, .. }
            | Self::Failed { plugin, .. }
            | Self::Cancelled { plugin }
            | Self::TimedOut { plugin } => plugin,
            Self::Refused(_) => "unknown",
        }
    }
}

/// Effective availability of one plugin, separate from authorization for a specific call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AvailabilityState {
    /// No registered plugin provides the capability.
    #[cfg_attr(not(test), allow(dead_code))]
    Unavailable,
    /// Registered but disabled for this Kernel generation.
    #[cfg_attr(not(test), allow(dead_code))]
    Disabled,
    /// Registered, but a required dependency is disabled, failed, blocked or stopped.
    Blocked,
    /// Registered with eligible dependencies; it will activate on the first call.
    Eligible,
    /// Activation is in progress; concurrent callers share it.
    Starting,
    /// Activated; the instance is ready.
    Ready,
    /// Activation or construction failed; an explicit retry is needed.
    Failed,
    /// The Kernel shut down.
    Stopped,
}

impl AvailabilityState {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Disabled => "disabled",
            Self::Blocked => "blocked",
            Self::Eligible => "eligible",
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
}

/// Availability with a short redacted reason. A plugin being registered never grants permission to
/// call it: the host checks authority before issuing a scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Availability {
    pub(crate) state: AvailabilityState,
    pub(crate) reason: Option<String>,
}

impl Availability {
    pub(crate) fn new(state: AvailabilityState, reason: Option<String>) -> Self {
        Self { state, reason }
    }

    /// Whether a call should be attempted: eligible (the first call may activate it), starting
    /// (wait for the shared activation) or ready. Every other state means unavailable or blocked.
    #[cfg(test)]
    pub(crate) fn may_serve(&self) -> bool {
        matches!(
            self.state,
            AvailabilityState::Eligible | AvailabilityState::Starting | AvailabilityState::Ready
        )
    }

    #[cfg(test)]
    pub(crate) fn unavailable(reason: &str) -> Self {
        Self::new(AvailabilityState::Unavailable, Some(reason.to_owned()))
    }
}

/// Outcome recorded for one call. Contains no payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Ok,
    Unavailable,
    Failed,
    Cancelled,
    TimedOut,
    Refused,
}

impl Outcome {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Unavailable => "unavailable",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::TimedOut => "timed_out",
            Self::Refused => "refused",
        }
    }
}

/// One bounded observation: plugin id, version, query key, scope, duration, outcome and a redacted
/// cause class. Never a payload, prompt, file path or credential.
#[cfg(test)]
#[derive(Clone, Debug)]
pub(crate) struct Observation {
    pub(crate) plugin_id: &'static str,
    pub(crate) plugin_version: &'static str,
    pub(crate) query_key: &'static str,
    pub(crate) scope: ScopeKind,
    pub(crate) outcome: Outcome,
    pub(crate) cause: Option<String>,
}

/// Inventory row for diagnostics: descriptor and effective availability.
#[derive(Clone, Debug)]
pub(crate) struct KernelPluginReport {
    pub(crate) descriptor: KernelPluginDescriptor,
    pub(crate) availability: Availability,
}
