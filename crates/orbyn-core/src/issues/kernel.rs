//! Compiled Kernel boundary for `issues.thread_state.read.v1` and
//! `issues.tracker_status.adapter.v1`. Strictly read-only: zero HTTP calls, zero writes,
//! zero credentials, zero `&Core` handles.

use std::sync::Once;

use orbyn_contracts::{IssueRef, IssueWatch, ThreadLinkSuggestion, TrackerKind, TrackerRow};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, HOST_API, IntegrationDescriptor, KernelPluginDescriptor, QueryHandler,
    ReadQuery, RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};
use crate::store::{Store, TrackerConnection};

pub(crate) const ISSUES_THREAD_STATE_QUERY_KEY: &str = "issues.thread_state.read.v1";
pub(crate) const ISSUES_TRACKER_STATUS_ADAPTER_KEY: &str = "issues.tracker_status.adapter.v1";
pub(crate) const INTEGRATION: IntegrationDescriptor = IntegrationDescriptor {
    id: "orbyn.issues.tracker-status",
    key: ISSUES_TRACKER_STATUS_ADAPTER_KEY,
    domain: "issues",
};

fn cancelled() -> CoreError {
    CoreError::Internal("the issues thread state read was cancelled before completion".into())
}
/// Narrow SQLite-only read-only reader for one thread's issue watches, suggestions, and links.
pub(crate) struct IssuesThreadReader<'a> {
    store: &'a Store,
    scope: RequestScope<'a>,
}
impl<'a> IssuesThreadReader<'a> {
    pub(crate) fn for_thread(store: &'a Store, thread_id: &'a str) -> Result<Self> {
        let scope = RequestScope::thread(thread_id)?;
        Ok(Self { store, scope })
    }
}
impl<'a> ScopedReader<'a> for IssuesThreadReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum IssuesThreadReadInput {
    Watches,
    Suggestions,
    Links(Option<Vec<IssueRef>>),
}
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub(crate) struct IssuesThreadState {
    pub(crate) watches: Vec<IssueWatch>,
    pub(crate) suggestions: Vec<ThreadLinkSuggestion>,
    pub(crate) links: Vec<IssueRef>,
}
pub(crate) struct IssuesThreadStateReadQuery;
impl ReadQuery for IssuesThreadStateReadQuery {
    const KEY: &'static str = ISSUES_THREAD_STATE_QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Thread;
    type Input = IssuesThreadReadInput;
    type Output = IssuesThreadState;
    type Reader<'a> = IssuesThreadReader<'a>;
}
pub(crate) const ISSUES_THREAD_STATE_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.issues.thread-state",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Thread,
    provides: ISSUES_THREAD_STATE_QUERY_KEY,
    requires: &[],
    client_view: None,
};
struct IssuesThreadStateHandler;
impl QueryHandler<IssuesThreadStateReadQuery> for IssuesThreadStateHandler {
    fn read(&self, call: Call<'_, IssuesThreadStateReadQuery>) -> Result<IssuesThreadState> {
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        let (store, id) = (call.reader.store, call.reader.scope.id());
        let mut st = IssuesThreadState::default();
        match call.input {
            IssuesThreadReadInput::Watches => {
                store.thread(id)?;
                let rows = store.issue_watches(Some(id))?;
                st.watches = rows.into_iter().map(Into::into).collect();
            }
            IssuesThreadReadInput::Suggestions => {
                store.thread(id)?;
                st.suggestions = store.list_link_suggestions(id)?;
            }
            IssuesThreadReadInput::Links(preloaded) => {
                st.links = match preloaded {
                    Some(links) => links,
                    None => store.issue_links()?.remove(id).unwrap_or_default(),
                };
            }
        }
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        Ok(st)
    }
}

pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<IssuesThreadStateReadQuery>(ISSUES_THREAD_STATE_PLUGIN, |_| {
        Ok(Box::new(IssuesThreadStateHandler) as Box<dyn QueryHandler<IssuesThreadStateReadQuery>>)
    })
}

impl Core {
    pub(in crate::issues) fn read_issues_thread_state(
        &self,
        thread_id: &str,
        input: IssuesThreadReadInput,
        original: impl FnOnce() -> Result<IssuesThreadState>,
    ) -> Result<IssuesThreadState> {
        if !self.kernel_read_selected(ISSUES_THREAD_STATE_QUERY_KEY) {
            return original();
        }
        let Ok(reader) = IssuesThreadReader::for_thread(&self.store, thread_id) else {
            return original();
        };
        static WARNED: Once = Once::new();
        self.invoke_or_original::<IssuesThreadStateReadQuery>(reader, input, &WARNED, original)
    }
}

/// Host-collected credential presence classification (never carries raw token values).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackerTokenState {
    Saved,
    Missing,
    KeychainUnavailable,
    OtherError,
}

/// Pure immutable tracker status projection for `issues.tracker_status.adapter.v1`.
pub(crate) fn project_tracker_statuses(
    inputs: &[(TrackerKind, Option<&TrackerConnection>, TrackerTokenState)],
    gh_installed: bool,
) -> Vec<TrackerRow> {
    inputs
        .iter()
        .map(|(tracker, conn, tok)| {
            use TrackerTokenState as Ts;
            let (connected, detail) = match (*tracker, conn.is_some(), *tok) {
                (TrackerKind::Github, _, _) if gh_installed => (true, None),
                (TrackerKind::Github, _, _) => (false, Some("gh is not installed".into())),
                (_, true, Ts::Saved) => (true, None),
                (_, true, Ts::Missing) => (false, Some("No token is saved".into())),
                (_, _, Ts::KeychainUnavailable) => {
                    (false, Some("There is no usable keychain here".into()))
                }
                _ => (false, None),
            };
            TrackerRow {
                tracker: *tracker,
                connected,
                scope: conn.and_then(|c| c.scopes.first().cloned()),
                host: conn.and_then(|c| c.host.clone()),
                detail,
            }
        })
        .collect()
}
