//! Compiled Kernel boundary for Browser Preview profile reads (`browser.previews.read.v1`)
//! and local server listener filtering (`browser.local_servers.adapter.v1`).
//!
//! Strictly read-only: zero writes, zero Chrome spawns, zero `&Core` handles, and zero
//! process kill handles. Chrome CDP `BrowserSession`, `PreviewManager::open`/`close`/frame
//! pump, `ShellBrowserHost`, and `Core::stop_server` remain 100% host-owned.

use std::path::{Path, PathBuf};

use orbyn_contracts::{BrowserProfile, LocalServer};

use super::servers::parse_lsof;
use super::{PreviewManager, lock};
use crate::error::{CoreError, Result};
use crate::plugins::kernel::{
    BuildResult, Call, HOST_API, IntegrationDescriptor, KernelPluginDescriptor, QueryHandler,
    ReadQuery, RegistryBuilder, RequestScope, ScopeKind, ScopedReader,
};
use crate::settings::preferences::stored_preference;
use crate::store::Store;

pub(crate) const BROWSER_PREVIEWS_QUERY_KEY: &str = "browser.previews.read.v1";
pub(crate) const LOCAL_SERVERS_ADAPTER_KEY: &str = "browser.local_servers.adapter.v1";

pub(crate) const INTEGRATION: IntegrationDescriptor = IntegrationDescriptor {
    id: "orbyn.browser.local-servers",
    key: LOCAL_SERVERS_ADAPTER_KEY,
    domain: "browser",
};

fn cancelled() -> CoreError {
    CoreError::Internal("the browser previews read was cancelled before completion".into())
}

/// Narrow read-only reader for Browser Preview profiles and in-use state.
/// Holds no `&Core`, spawns no Chrome processes, exposes no write or kill handles.
pub(crate) struct BrowserPreviewsReader<'a> {
    store: &'a Store,
    previews: &'a PreviewManager,
    scope: RequestScope<'a>,
}
impl<'a> BrowserPreviewsReader<'a> {
    pub(crate) fn for_device(store: &'a Store, previews: &'a PreviewManager) -> Self {
        Self {
            store,
            previews,
            scope: RequestScope::device(),
        }
    }

    fn browser_profiles(&self) -> Result<Vec<BrowserProfile>> {
        let list = stored_preference(self.store, "preview_profiles", None)?;
        let tabs = lock(&self.previews.tabs);
        Ok(list
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|entry| {
                let text = |key: &str| entry.get(key)?.as_str().map(str::to_owned);
                let (id, name) = (text("id")?, text("name")?);
                let in_use = tabs
                    .values()
                    .any(|tab| lock(&tab.info).profile.as_deref() == Some(id.as_str()));
                Some(BrowserProfile { id, name, in_use })
            })
            .collect())
    }
}
impl<'a> ScopedReader<'a> for BrowserPreviewsReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        self.scope
    }
}

pub(crate) struct BrowserPreviewsReadQuery;
impl ReadQuery for BrowserPreviewsReadQuery {
    const KEY: &'static str = BROWSER_PREVIEWS_QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Device;
    type Input = ();
    type Output = Vec<BrowserProfile>;
    type Reader<'a> = BrowserPreviewsReader<'a>;
}

pub(crate) const BROWSER_PREVIEWS_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.browser.previews",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Device,
    provides: BROWSER_PREVIEWS_QUERY_KEY,
    requires: &[],
    client_view: None,
};

struct BrowserPreviewsHandler;

impl QueryHandler<BrowserPreviewsReadQuery> for BrowserPreviewsHandler {
    fn read(&self, call: Call<'_, BrowserPreviewsReadQuery>) -> Result<Vec<BrowserProfile>> {
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        let profiles = call.reader.browser_profiles()?;
        if call.cancel.is_cancelled() {
            return Err(cancelled());
        }
        Ok(profiles)
    }
}

pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<BrowserPreviewsReadQuery>(BROWSER_PREVIEWS_PLUGIN, |_| {
        Ok(Box::new(BrowserPreviewsHandler) as Box<dyn QueryHandler<BrowserPreviewsReadQuery>>)
    })
}

/// Pure listener filtering for `browser.local_servers.adapter.v1`.
/// Never spawns subprocesses or holds kill handles; listeners outside `checkout` are filtered out.
pub(crate) fn filter_local_servers(
    parsed: Vec<(u32, String, u16)>,
    checkout: &Path,
    allow_unknown_folder: bool,
    mut folder_of: impl FnMut(u32) -> Option<PathBuf>,
) -> Vec<LocalServer> {
    parsed
        .into_iter()
        .filter_map(|(pid, process, port)| {
            let in_checkout = folder_of(pid)
                .and_then(|folder| crate::util::canonicalize(&folder).ok())
                .map(|folder| folder.starts_with(checkout));
            let keep = if allow_unknown_folder {
                in_checkout != Some(false)
            } else {
                in_checkout == Some(true)
            };
            keep.then_some(LocalServer {
                port,
                pid,
                process,
                in_checkout: in_checkout == Some(true),
            })
        })
        .collect()
}

/// Pure `lsof -Fpcn` parsing and checkout-folder filtering for `browser.local_servers.adapter.v1`.
pub(crate) fn project_lsof_servers(
    lsof_output: &str,
    checkout: &Path,
    folder_of: impl FnMut(u32) -> Option<PathBuf>,
) -> Vec<LocalServer> {
    filter_local_servers(parse_lsof(lsof_output), checkout, false, folder_of)
}
