use crate::credentials::{CredentialError, Credentials};
use crate::error::CoreError;
use crate::issues::IssueQuery;
use crate::issues::shared::source::ScopeList;
use crate::store::tracker_name;
use crate::util::swr;
use orbyn_contracts::TrackerKind;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::source::IssueSource;

pub(in crate::issues) const CACHE_FOR: Duration = Duration::from_secs(30);

pub(crate) struct IssueDesk {
    credentials: Mutex<Credentials>,
    pub(in crate::issues) sources: Mutex<HashMap<TrackerKind, Arc<dyn IssueSource>>>,
    pub(in crate::issues) cache: Mutex<Listings>,
    /// Linear's teams fallback, which every no-scope read would otherwise ask for again.
    scope_cache: Mutex<HashMap<String, (Instant, Vec<String>)>>,
    /// Tests send the reader GitLab builds to a local fake server instead of the stored host.
    #[cfg(test)]
    gitlab_test_base: Mutex<Option<String>>,
    /// Tests send the reader Forgejo builds to a local fake server instead of the stored host.
    #[cfg(test)]
    forgejo_test_base: Mutex<Option<String>>,
    /// Tests send the reader Azure DevOps builds to a local fake server instead of the stored host.
    #[cfg(test)]
    azure_test_base: Mutex<Option<String>>,
    /// Tests send the reader Linear builds to a local fake server instead of the fixed host.
    #[cfg(test)]
    linear_test_base: Mutex<Option<String>>,
}

/// The 30-second listing cache, and how many times the cache has been dropped.
///
/// A listing asks the tracker without holding the lock, so a write can land while it is out. The count is bumped under
/// the same lock that drops the entries: a listing whose count changed while it was out leaves its answer out of the
/// cache, so a write is never undone by a request it overlapped.
#[derive(Default)]
pub(in crate::issues) struct Listings {
    /// How many times the cache has been dropped. A listing compares the value it started with to the value it finds.
    pub(in crate::issues) dropped: u64,
    pub(in crate::issues) entries: HashMap<String, (Instant, ScopeList)>,
}

impl Listings {
    /// One listing, as it was cached, while it is younger than [`CACHE_FOR`].
    pub(in crate::issues) fn get(&self, key: &str) -> Option<ScopeList> {
        let (at, list) = self.entries.get(key)?;
        (at.elapsed() < CACHE_FOR).then(|| list.clone())
    }

    /// Caches one listing, unless the cache was dropped while that listing was out. A request that overlapped a write
    /// may be answered from the tracker as it was before that write, so its answer must not become the next page.
    pub(in crate::issues) fn put_since(&mut self, dropped: u64, key: String, list: ScopeList) {
        if self.dropped == dropped {
            self.entries.insert(key, (Instant::now(), list));
        }
    }

    /// Drops every entry and bumps [`Self::dropped`], so a listing already out cannot cache its answer.
    pub(in crate::issues) fn drop_all(&mut self) {
        self.entries.clear();
        self.dropped += 1;
    }

    /// Drops every entry whose key starts with `prefix`, bumping [`Self::dropped`] like [`Self::drop_all`]. A prefix
    /// ends at a [`swr::key`] separator, so it always names a whole scope and never the start of a longer name
    /// (see [`IssueDesk::scope_prefix`]).
    pub(in crate::issues) fn drop_prefixed(&mut self, prefix: &str) {
        self.entries.retain(|key, _| !key.starts_with(prefix));
        self.dropped += 1;
    }
}

impl IssueDesk {
    pub(crate) fn new(credentials: Credentials) -> Self {
        Self {
            credentials: Mutex::new(credentials),
            sources: Mutex::new(HashMap::new()),
            cache: Mutex::new(Listings::default()),
            scope_cache: Mutex::new(HashMap::new()),
            #[cfg(test)]
            gitlab_test_base: Mutex::new(None),
            #[cfg(test)]
            forgejo_test_base: Mutex::new(None),
            #[cfg(test)]
            azure_test_base: Mutex::new(None),
            #[cfg(test)]
            linear_test_base: Mutex::new(None),
        }
    }

    pub(in crate::issues) fn creds(&self) -> Credentials {
        self.credentials
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[cfg(test)]
    pub(crate) fn set_credentials(&self, credentials: Credentials) {
        *self
            .credentials
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = credentials;
    }

    #[cfg(test)]
    pub(crate) fn set_source(&self, kind: TrackerKind, source: Arc<dyn IssueSource>) {
        self.sources
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(kind, source);
    }

    /// A local plain-http server the GitLab source built by `gitlab_source` talks to, in tests only.
    #[cfg(test)]
    pub(crate) fn set_gitlab_test_base(&self, base: &str) {
        *self
            .gitlab_test_base
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(base.trim_end_matches('/').to_owned());
    }

    #[cfg(test)]
    pub(in crate::issues) fn gitlab_test_base(&self) -> Option<String> {
        self.gitlab_test_base
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// A local plain-http server the Forgejo source built by `forgejo_source` talks to, in tests only.
    #[cfg(test)]
    pub(crate) fn set_forgejo_test_base(&self, base: &str) {
        *self
            .forgejo_test_base
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(base.trim_end_matches('/').to_owned());
    }

    #[cfg(test)]
    pub(in crate::issues) fn forgejo_test_base(&self) -> Option<String> {
        self.forgejo_test_base
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// A local plain-http server the Azure DevOps source built by `azure_source` talks to, in tests only.
    #[cfg(test)]
    pub(crate) fn set_azure_test_base(&self, base: &str) {
        *self
            .azure_test_base
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(base.trim_end_matches('/').to_owned());
    }

    #[cfg(test)]
    pub(in crate::issues) fn azure_test_base(&self) -> Option<String> {
        self.azure_test_base
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// A local plain-http server the Linear source built by `linear_source` talks to, in tests only.
    #[cfg(test)]
    pub(crate) fn set_linear_test_base(&self, base: &str) {
        *self
            .linear_test_base
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(base.trim_end_matches('/').to_owned());
    }

    #[cfg(test)]
    pub(in crate::issues) fn linear_test_base(&self) -> Option<String> {
        self.linear_test_base
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// A tracker-named scope list cached for [`CACHE_FOR`]. Only the Linear teams fallback uses this.
    pub(in crate::issues) fn cached_scopes(&self, key: &str) -> Option<Vec<String>> {
        let cache = self
            .scope_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (at, scopes) = cache.get(key)?;
        (at.elapsed() < CACHE_FOR).then(|| scopes.clone())
    }

    pub(in crate::issues) fn cache_scopes(&self, key: &str, scopes: Vec<String>) {
        self.scope_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.to_owned(), (Instant::now(), scopes));
    }

    pub(in crate::issues) fn clear_scopes(&self) {
        self.scope_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// The key one listing is cached under: its connection's tracker and scope, then every filter, sort, limit and
    /// page the query carries. [`Self::scope_prefix`] names the part a write drops.
    pub(in crate::issues) fn list_key(
        kind: TrackerKind,
        scope: &str,
        query: &IssueQuery,
        include_counts: bool,
    ) -> String {
        if include_counts {
            format!("{}{query:?}", Self::scope_prefix(kind, scope))
        } else {
            format!("{}nocounts:{query:?}", Self::scope_prefix(kind, scope))
        }
    }

    /// What every cached listing of one connection's scope starts with: the tracker and the scope, each ending at a
    /// [`swr::key`] separator, then the query's `Debug`. The separator is a control character and a scope with a
    /// control character is refused, so a scope's prefix ends exactly where its name ends: the prefix of
    /// `org/Project` matches no page of `org/Project Two`, whose name only starts with the written one.
    pub(in crate::issues) fn scope_prefix(kind: TrackerKind, scope: &str) -> String {
        swr::key(&[tracker_name(kind), scope])
    }

    /// Drops every cached listing of one connection's scope, whatever its filter, sort or page, after a write whose
    /// effect reaches it (docs/issues.md, "Cache"). The scope is as narrow as the write: the tracker itself applies
    /// the filters, so which cached pages the changed issue belongs to cannot be known here, while the connection
    /// and scope of the write name every page it can reach. Pages of other scopes and connections stay.
    pub(crate) fn scope_changed(&self, kind: TrackerKind, scope: &str) {
        let prefix = Self::scope_prefix(kind, scope);
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drop_prefixed(prefix.as_str());
    }

    /// Drops every cached listing, because the connection one was cached from is gone: a connect and a disconnect both
    /// change which tracker the next listing asks. A test whose fake tracker changed its answer inside the cache window
    /// without a write has no scope to drop, so it drops all of it too.
    pub(in crate::issues) fn drop_listings(&self) {
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drop_all();
    }

    /// Drops the whole 30-second listing cache. Tests call it between passes when a fake tracker changes its answer
    /// inside the cache window without a write; a real write drops its own scope at once (`scope_changed`), and a
    /// connect or disconnect drops everything, because the connection it was cached from is gone.
    #[cfg(test)]
    pub(crate) fn clear_cache(&self) {
        self.drop_listings();
    }
}

pub(in crate::issues) fn credential_error(error: CredentialError) -> CoreError {
    match error {
        CredentialError::InvalidKey => {
            CoreError::Invalid("The token is empty, too long or has a space or line break.".into())
        }
        CredentialError::Unavailable => CoreError::Unsupported(
            "There is no usable keychain here, so a token cannot be saved.".into(),
        ),
        CredentialError::Blocked => {
            CoreError::Unsupported("The keychain refused for now. Unlock it and try again.".into())
        }
        CredentialError::UnknownEngine | CredentialError::Off | CredentialError::Failed => {
            CoreError::Internal("The keychain failed.".into())
        }
    }
}
