//! Step-watch and linked-pull reads as compiled Kernel queries (`scm.step_watches.read.v1`,
//! `scm.linked_pulls.read.v1`). SQLite-only readers: zero subprocesses, zero writes.

use orbyn_contracts::{PullRequest, StepWatch};

use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, HOST_API, KernelPluginDescriptor, QueryHandler, ReadQuery, RegistryBuilder,
    RequestScope, ScopeKind, ScopedReader,
};
use crate::store::Store;

pub(crate) const STEP_WATCHES_QUERY_KEY: &str = "scm.step_watches.read.v1";
pub(crate) const LINKED_PULLS_QUERY_KEY: &str = "scm.linked_pulls.read.v1";

fn cancelled() -> CoreError {
    CoreError::Internal("the scm read was cancelled before completion".into())
}
fn untrusted_repo() -> CoreError {
    CoreError::RepoUntrusted("Trust this repository before using it.".into())
}
fn secondary_trusted(store: &Store, project_id: &str, repo_id: &str) -> Result<bool> {
    Ok(store.repo(project_id, repo_id)?.is_none_or(|r| r.trusted))
}
/// Narrow read-only SQLite reader for step-watch cards and secondary-repo trust checks.
pub(crate) struct StepWatchReader<'a> {
    store: &'a Store,
    scope: RequestScope<'a>,
}
impl<'a> StepWatchReader<'a> {
    pub(crate) fn for_project(store: &'a Store, project_id: &'a str) -> Result<Self> {
        RequestScope::project(project_id).map(|scope| Self { store, scope })
    }
    pub(crate) fn for_all(store: &'a Store) -> Result<Self> {
        RequestScope::project("*").map(|scope| Self { store, scope })
    }
    fn secondary_repo_trusted(&self, project_id: &str, repo_id: &str) -> Result<bool> {
        secondary_trusted(self.store, project_id, repo_id)
    }
    fn cards(&self, p: Option<&str>, t: Option<&str>, r: Option<&str>) -> Result<Vec<StepWatch>> {
        self.store.step_cards_readonly(p, t, r)
    }
}
impl<'a> ScopedReader<'a> for StepWatchReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}
pub(crate) enum StepWatchFilter {
    Project(String),
    Thread(String, String, String),
    NeedsYou,
}
pub(crate) struct StepWatchQuery;
impl ReadQuery for StepWatchQuery {
    const KEY: &'static str = STEP_WATCHES_QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Project;
    type Input = (StepWatchFilter, bool);
    type Output = Vec<StepWatch>;
    type Reader<'a> = StepWatchReader<'a>;
}
pub(crate) const STEP_WATCHES_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.scm.step-watches",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Project,
    provides: STEP_WATCHES_QUERY_KEY,
    requires: &[],
    client_view: None,
};
struct StepWatchHandler;
impl QueryHandler<StepWatchQuery> for StepWatchHandler {
    fn read(&self, call: Call<'_, StepWatchQuery>) -> Result<Vec<StepWatch>> {
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        let mut rows = match &call.input.0 {
            StepWatchFilter::Project(p) => call.reader.cards(Some(p), None, None)?,
            StepWatchFilter::Thread(p, t, r) => {
                if r != p && !call.reader.secondary_repo_trusted(p, r)? {
                    return Err(untrusted_repo());
                }
                call.reader.cards(Some(p), Some(t), Some(r))?
            }
            StepWatchFilter::NeedsYou => call.reader.cards(None, None, None)?,
        };
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        if !call.input.1 {
            for r in &mut rows {
                if r.active && r.coverage != "stale" {
                    r.coverage = "paused".into();
                }
            }
        }
        Ok(rows)
    }
}
/// Narrow read-only SQLite reader for a thread's linked pull requests and repo trust state.
pub(crate) struct LinkedPullsReader<'a> {
    store: &'a Store,
    scope: RequestScope<'a>,
}
impl<'a> LinkedPullsReader<'a> {
    pub(crate) fn for_thread(store: &'a Store, thread_id: &'a str) -> Result<Self> {
        RequestScope::thread(thread_id).map(|scope| Self { store, scope })
    }
    fn secondary_repo_trusted(&self, project_id: &str, repo_id: &str) -> Result<bool> {
        secondary_trusted(self.store, project_id, repo_id)
    }
    fn linked_pulls(&self, repo_id: &str) -> Result<Vec<PullRequest>> {
        self.store.linked_pulls(self.scope.id(), repo_id)
    }
}
impl<'a> ScopedReader<'a> for LinkedPullsReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}
pub(crate) struct LinkedPullsQuery;
impl ReadQuery for LinkedPullsQuery {
    const KEY: &'static str = LINKED_PULLS_QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Thread;
    type Input = (String, String);
    type Output = Vec<PullRequest>;
    type Reader<'a> = LinkedPullsReader<'a>;
}
pub(crate) const LINKED_PULLS_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.scm.linked-pulls",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Thread,
    provides: LINKED_PULLS_QUERY_KEY,
    requires: &[],
    client_view: None,
};
struct LinkedPullsHandler;
impl QueryHandler<LinkedPullsQuery> for LinkedPullsHandler {
    fn read(&self, call: Call<'_, LinkedPullsQuery>) -> Result<Vec<PullRequest>> {
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        let (p, r) = (&call.input.0, &call.input.1);
        if r != p && !call.reader.secondary_repo_trusted(p, r)? {
            return Err(untrusted_repo());
        }
        let pulls = call.reader.linked_pulls(r)?;
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        Ok(pulls)
    }
}
pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<StepWatchQuery>(STEP_WATCHES_PLUGIN, |_| {
        Ok(Box::new(StepWatchHandler) as Box<dyn QueryHandler<StepWatchQuery>>)
    })?;
    builder.register_query::<LinkedPullsQuery>(LINKED_PULLS_PLUGIN, |_| {
        Ok(Box::new(LinkedPullsHandler) as Box<dyn QueryHandler<LinkedPullsQuery>>)
    })
}
