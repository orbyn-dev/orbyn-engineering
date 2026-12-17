//! Session plan read as a compiled Kernel query (`thread.plan.read.v1`).
//!
//! The host issues a thread scope and a narrow [`PlanReader`] from the route's thread id; the scope
//! is shape-validated only and the store resolves the thread. The query adds no authority gate of
//! its own (the original read has none) and only reads the latest-revision snapshot for its thread.
//! The original `Core::session_plan_original` remains the fallback while the selector proves parity.

use std::sync::Arc;

use orbyn_contracts::SessionPlanState;

use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery, RegistryBuilder,
    ScopeKind,
};
use crate::store::Store;

/// Stable query key and host-selection name for the registered session plan read.
pub(crate) const QUERY_KEY: &str = "thread.plan.read.v1";
/// Stable client view id for the existing Chief plan dock.
pub(crate) const CLIENT_VIEW_ID: &str = "thread.chief-plan.v1";

/// The narrow reader the host issues for one thread: the latest-revision session plan snapshot and
/// nothing else. It performs no authority check of its own.
pub(crate) struct PlanReader {
    store: Arc<Store>,
    thread_id: String,
}

impl PlanReader {
    pub(crate) fn for_thread(store: Arc<Store>, thread_id: String) -> Self {
        Self { store, thread_id }
    }

    pub(crate) fn thread_id(&self) -> &str {
        &self.thread_id
    }

    fn read(&self) -> Result<SessionPlanState> {
        self.store.session_plan(&self.thread_id)
    }
}

/// The typed read query registered for the thread session plan.
pub(crate) struct PlanQuery;

impl ReadQuery for PlanQuery {
    const KEY: &'static str = QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Thread;
    type Input = ();
    type Output = SessionPlanState;
    type Reader = PlanReader;
}

pub(crate) const PLAN_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.thread.session-plan",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Thread,
    provides: QUERY_KEY,
    requires: &[],
    client_view: Some(CLIENT_VIEW_ID),
};

struct PlanHandler;

impl QueryHandler<PlanQuery> for PlanHandler {
    fn read(&self, call: Call<'_, PlanQuery>) -> Result<SessionPlanState> {
        if call.reader.thread_id() != call.scope.id() {
            return Err(CoreError::Internal(
                "the plan reader and the host scope name different threads".into(),
            ));
        }
        if call.cancel.is_cancelled() {
            return Err(CoreError::Internal(
                "the plan read was cancelled before completion".into(),
            ));
        }
        call.reader.read()
    }
}

/// Registers the thread session-plan read. It requires no service: the store read is one snapshot
/// query, so a separate snapshot-provider plugin would be speculative.
pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<PlanQuery>(PLAN_PLUGIN, |_deps| {
        Ok(Box::new(PlanHandler) as Box<dyn QueryHandler<PlanQuery>>)
    })
}

#[cfg(test)]
mod tests;
