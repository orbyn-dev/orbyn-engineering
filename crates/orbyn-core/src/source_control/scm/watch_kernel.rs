//! Thread pull-watch read as a compiled Kernel query (`scm.thread_watches.read.v1`).
//!
//! The host resolves the active repository scope (`scoped_thread` + `pull_repo`) before entering
//! the plugin and hands in a narrow [`PullWatchReader`] scoped to one thread. The handler re-checks
//! secondary repository trust and cancellation, filters stored watches to the resolved repository,
//! and spawns no child processes (`watch_pulls` / `check_watch` / `forge::*` stay host-owned).

use orbyn_contracts::PullWatch;

use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery, RegistryBuilder,
    RequestScope, ScopeKind, ScopedReader,
};
use crate::store::{Store, WatchRow};

/// Stable query key and host-selection name for the registered thread pull-watch read.
pub(crate) const QUERY_KEY: &str = "scm.thread_watches.read.v1";

/// Narrow reader issued by the host for one thread's pull watches and secondary repo trust state.
pub(crate) struct PullWatchReader<'a> {
    store: &'a Store,
    scope: RequestScope<'a>,
}

impl<'a> PullWatchReader<'a> {
    pub(crate) fn for_thread(store: &'a Store, thread_id: &'a str) -> Result<Self> {
        let scope = RequestScope::thread(thread_id)?;
        Ok(Self { store, scope })
    }

    pub(crate) fn pull_watches(&self) -> Result<Vec<WatchRow>> {
        self.store.pull_watches(Some(self.scope.id()))
    }

    /// Matches `Core::scoped_thread`: a secondary repo row still present in `project_repos` must be
    /// trusted; a removed row (`None`) keeps working for an existing worktree.
    pub(crate) fn secondary_repo_trusted(&self, project_id: &str, repo_id: &str) -> Result<bool> {
        Ok(self
            .store
            .repo(project_id, repo_id)?
            .is_none_or(|row| row.trusted))
    }
}

#[cfg(test)]
pub(super) fn untrust_secondary_repo_for_test(store: &Store, repo_id: &str) {
    store
        .writer_for_test()
        .execute(
            "UPDATE project_repos SET trusted = 0 WHERE id = ?1",
            [repo_id],
        )
        .unwrap();
}

impl<'a> ScopedReader<'a> for PullWatchReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}

/// Host-resolved thread project and repository id for the watch filter.
pub(crate) struct PullWatchInput {
    pub(crate) project_id: String,
    pub(crate) repo_id: String,
}

/// Typed read query registered for a thread's pull watches.
pub(crate) struct PullWatchQuery;

impl ReadQuery for PullWatchQuery {
    const KEY: &'static str = QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Thread;
    type Input = PullWatchInput;
    type Output = Vec<PullWatch>;
    type Reader<'a> = PullWatchReader<'a>;
}

pub(crate) const PULL_WATCH_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.scm.thread-watches",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Thread,
    provides: QUERY_KEY,
    requires: &[],
    client_view: None,
};

struct PullWatchHandler;

impl QueryHandler<PullWatchQuery> for PullWatchHandler {
    fn read(&self, call: Call<'_, PullWatchQuery>) -> Result<Vec<PullWatch>> {
        if call.cancel.is_cancelled() {
            return Err(CoreError::Internal(
                "the pull watch read was cancelled before completion".into(),
            ));
        }
        if call.input.repo_id != call.input.project_id
            && !call
                .reader
                .secondary_repo_trusted(&call.input.project_id, &call.input.repo_id)?
        {
            return Err(CoreError::RepoUntrusted(
                "Trust this repository before using it.".into(),
            ));
        }
        let rows = call.reader.pull_watches()?;
        if call.cancel.is_cancelled() {
            return Err(CoreError::Internal(
                "the pull watch read was cancelled before completion".into(),
            ));
        }
        Ok(rows
            .into_iter()
            .filter(|row| row.repo_id == call.input.repo_id)
            .map(|row| PullWatch {
                thread_id: row.thread_id,
                repo_id: row.repo_id,
                number: row.number,
                created_at: row.created_at,
            })
            .collect())
    }
}

/// Registers the thread pull-watch read query in the compiled Kernel registry.
pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<PullWatchQuery>(PULL_WATCH_PLUGIN, |_deps| {
        Ok(Box::new(PullWatchHandler) as Box<dyn QueryHandler<PullWatchQuery>>)
    })
}
